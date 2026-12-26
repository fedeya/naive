use super::*;
use crate::net::Net;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(10);
const SECRET: &str = "Bearer upstream-secret";

/// One request as the upstream received it, with the connection to answer on.
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    stream: TcpStream,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str())
    }

    async fn answer(mut self, status: u16, headers: &[(&str, &str)], body: &str) {
        self.begin(status, headers).await;
        self.stream.write_all(body.as_bytes()).await.unwrap();
    }

    /// Send the head of a response whose body ends with the connection.
    async fn begin(&mut self, status: u16, headers: &[(&str, &str)]) {
        let mut head = format!("HTTP/1.1 {status} Stub\r\nconnection: close\r\n");
        for (name, value) in headers {
            head += &format!("{name}: {value}\r\n");
        }
        self.stream
            .write_all((head + "\r\n").as_bytes())
            .await
            .unwrap();
    }

    /// Whether the relay hung up instead of waiting for more.
    async fn hung_up(&mut self) -> bool {
        let mut rest = [0; 16];
        matches!(
            timeout(WAIT, self.stream.read(&mut rest)).await,
            Ok(Ok(0) | Err(_))
        )
    }
}

/// An upstream that hands each request to the test.
async fn stub() -> (String, mpsc::UnboundedReceiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (seen, requests) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut data = vec![];
            let end = loop {
                if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    break end;
                }
                let mut more = [0; 4096];
                match stream.read(&mut more).await {
                    Ok(n) if n > 0 => data.extend(&more[..n]),
                    _ => break 0,
                }
            };
            let head = String::from_utf8_lossy(&data[..end]).into_owned();
            let mut lines = head.split("\r\n");
            let mut first = lines.next().unwrap_or_default().split(' ');
            let method = first.next().unwrap_or_default().to_owned();
            let path = first.next().unwrap_or_default().to_owned();
            let headers: Vec<_> = lines
                .filter_map(|line| line.split_once(": "))
                .map(|(name, value)| (name.to_lowercase(), value.to_owned()))
                .collect();
            let length = headers.iter().find(|(name, _)| name == "content-length");
            let length = length.map_or(0, |(_, value)| value.parse().unwrap());
            let mut body = data[(end + 4).min(data.len())..].to_vec();
            while body.len() < length {
                let mut more = [0; 4096];
                match stream.read(&mut more).await {
                    Ok(n) if n > 0 => body.extend(&more[..n]),
                    _ => break,
                }
            }
            let request = Seen {
                method,
                path,
                headers,
                body,
                stream,
            };
            if seen.send(request).is_err() {
                break;
            }
        }
    });
    (format!("http://{address}"), requests)
}

/// What the bundled MCP module asks for.
fn spec(url: &str) -> RelaySpec {
    let list = |names: &[&str]| names.iter().map(|name| name.to_string()).collect();
    RelaySpec {
        url: url.into(),
        paths: false,
        headers: vec![
            ("Authorization".into(), SECRET.into()),
            ("X-Team".into(), "docs".into()),
        ],
        forward: list(&["accept", "content-type", "last-event-id", "mcp-*"]),
        methods: list(&["GET", "POST", "DELETE"]),
        claim: list(&["mcp-session-id"]),
        max_bytes: 64,
        timeout: WAIT,
        report: vec![],
        replace: vec![],
    }
}

fn agent() -> Client {
    Client::builder().no_proxy().build().unwrap()
}

async fn next(requests: &mut mpsc::UnboundedReceiver<Seen>) -> Seen {
    timeout(WAIT, requests.recv()).await.unwrap().unwrap()
}

async fn result(net: &mut Net) -> (u64, RelayResult) {
    match timeout(WAIT, net.next()).await.unwrap() {
        (id, NetEvent::Relayed(result)) => (id, result),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn a_request_reaches_the_upstream_with_its_headers_and_without_the_relay_credential() {
    let (upstream, mut requests) = stub().await;
    let mut net = Net::new();
    let relays = net.relays();
    let entry = relays
        .open(7, spec(&format!("{upstream}/mcp?team=a")), None)
        .unwrap();
    assert!(entry.url.starts_with("http://127.0.0.1:") && entry.url.ends_with("/7"));
    assert_eq!(entry.token.len(), 64);

    let post = agent()
        .post(&entry.url)
        .bearer_auth(&entry.token)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .header("cookie", "agent=1")
        .header("x-team", "agent")
        .header("x-other", "agent")
        .body(r#"{"method":"initialize"}"#);
    let sent = tokio::spawn(post.send());
    let seen = next(&mut requests).await;
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("POST", "/mcp?team=a")
    );
    assert_eq!(seen.body, br#"{"method":"initialize"}"#);
    assert_eq!(seen.header("authorization"), Some(SECRET));
    assert_eq!(seen.header("x-team"), Some("docs"));
    assert_eq!(seen.header("content-type"), Some("application/json"));
    assert_eq!(
        seen.header("accept"),
        Some("application/json, text/event-stream")
    );
    assert_eq!(seen.header("mcp-protocol-version"), Some("2025-06-18"));
    assert_eq!(seen.header("cookie"), None);
    assert_eq!(seen.header("x-other"), None);
    // The credential of the relay stays on this machine.
    let all = format!("{:?}", seen.headers);
    assert!(!all.contains(&entry.token), "{all}");
    let headers = [
        ("content-type", "application/json"),
        ("mcp-session-id", "abc"),
        ("set-cookie", "upstream=1"),
        ("x-internal", "1"),
    ];
    seen.answer(200, &headers, r#"{"result":{}}"#).await;

    let response = sent.await.unwrap().unwrap();
    assert_eq!(response.status(), 200);
    let headers = response.headers();
    assert_eq!(headers["content-type"], "application/json");
    assert_eq!(headers["mcp-session-id"], "abc");
    assert!(!headers.contains_key("set-cookie") && !headers.contains_key("x-internal"));
    assert_eq!(response.text().await.unwrap(), r#"{"result":{}}"#);
    let answered = RelayResult {
        generation: 0,
        method: "POST".into(),
        path: None,
        status: Some(200),
        error: None,
        headers: vec![],
        missed: 0,
    };
    assert_eq!(result(&mut net).await, (7, answered));
}

#[tokio::test]
async fn refused_requests_never_reach_the_upstream() {
    let (upstream, mut requests) = stub().await;
    let mut net = Net::new();
    let relays = net.relays();
    let entry = relays.open(1, spec(&upstream), None).unwrap();
    let other = relays.open(2, spec(&upstream), None).unwrap();
    let agent = agent();
    let post = |url: &str, token: &str| agent.post(url).bearer_auth(token).body("{}");
    let status = |request: reqwest::RequestBuilder| async {
        timeout(WAIT, request.send())
            .await
            .unwrap()
            .unwrap()
            .status()
    };
    let base = entry.url.strip_suffix("/1").unwrap();

    // Only the credential of this relay opens it.
    assert_eq!(status(agent.post(&entry.url).body("{}")).await, 401);
    assert_eq!(status(post(&entry.url, &other.token)).await, 401);
    assert_eq!(status(post(&entry.url, SECRET)).await, 401);
    let basic = agent.post(&entry.url).basic_auth(&entry.token, Some(""));
    assert_eq!(status(basic).await, 401);
    // The address names one relay and nothing else.
    for path in ["/3", "/", "/1/more", "/01x", "//example.com/1"] {
        let url = format!("{base}{path}");
        assert_eq!(status(post(&url, &entry.token)).await, 401, "{path}");
    }
    // A page in a browser always says where it comes from.
    let page = post(&entry.url, &entry.token).header("origin", "https://example.com");
    assert_eq!(status(page).await, 403);
    let put = agent.put(&entry.url).bearer_auth(&entry.token).body("{}");
    assert_eq!(status(put).await, 405);
    // A session that this relay never issued belongs to someone else.
    let stolen = post(&entry.url, &entry.token).header("mcp-session-id", "abc");
    assert_eq!(status(stolen).await, 404);
    let large = post(&entry.url, &entry.token).body("x".repeat(65));
    assert_eq!(status(large).await, 413);

    // A body that announces no size is counted as it arrives.
    let address = base.strip_prefix("http://").unwrap();
    let mut raw = TcpStream::connect(address).await.unwrap();
    let head = format!(
        "POST /1 HTTP/1.1\r\nhost: {address}\r\nauthorization: Bearer {}\r\n\
         transfer-encoding: chunked\r\n\r\n",
        entry.token
    );
    raw.write_all(head.as_bytes()).await.unwrap();
    for _ in 0..5 {
        raw.write_all(b"10\r\n0123456789abcdef\r\n").await.unwrap();
    }
    let mut answer = [0; 12];
    timeout(WAIT, raw.read_exact(&mut answer))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&answer, b"HTTP/1.1 413");

    // A closed relay and one whose session was deleted stop at once.
    relays.close(1);
    assert_eq!(status(post(&entry.url, &entry.token)).await, 401);
    let entry = relays.open(3, spec(&upstream), Some(4)).unwrap();
    // Changing what it forwards does not let it outlive the session.
    relays.set(3, spec(&upstream)).unwrap();
    relays.retain(|session| session != 4);
    assert_eq!(status(post(&entry.url, &entry.token)).await, 401);
    // Its owner hears that it ended.
    let ended = timeout(WAIT, net.next()).await.unwrap();
    assert_eq!(ended, (3, NetEvent::Closed(None)));
    // The other relay still answers, so the stub was reachable all along.
    let sent = tokio::spawn(post(&other.url, &other.token).send());
    let seen = next(&mut requests).await;
    assert_eq!(seen.body, b"{}");
    seen.answer(200, &[], "").await;
    assert_eq!(sent.await.unwrap().unwrap().status(), 200);
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn a_session_belongs_to_the_relay_that_received_it() {
    let (upstream, mut requests) = stub().await;
    let net = Net::new();
    let relays = net.relays();
    let first = relays.open(1, spec(&upstream), None).unwrap();
    let second = relays.open(2, spec(&upstream), None).unwrap();
    let agent = agent();
    let post = |entry: &RelayEntry| agent.post(&entry.url).bearer_auth(&entry.token);

    let sent = tokio::spawn(post(&first).send());
    let seen = next(&mut requests).await;
    seen.answer(200, &[("mcp-session-id", "abc")], "").await;
    sent.await.unwrap().unwrap();

    let other = post(&second).header("mcp-session-id", "abc").send();
    assert_eq!(timeout(WAIT, other).await.unwrap().unwrap().status(), 404);
    // Changing what the relay forwards keeps its address, credential and sessions.
    let mut changed = spec(&upstream);
    changed.headers = vec![("Authorization".into(), "Bearer rotated".into())];
    relays.set(1, changed).unwrap();
    assert!(relays.set(9, spec(&upstream)).is_err());
    let sent = tokio::spawn(post(&first).header("mcp-session-id", "abc").send());
    let seen = next(&mut requests).await;
    assert_eq!(seen.header("mcp-session-id"), Some("abc"));
    assert_eq!(seen.header("authorization"), Some("Bearer rotated"));
    assert_eq!(seen.header("x-team"), None);
    seen.answer(202, &[], "").await;
    assert_eq!(sent.await.unwrap().unwrap().status(), 202);
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn a_stream_passes_as_it_arrives_and_ends_with_the_caller_or_the_relay() {
    let (upstream, mut requests) = stub().await;
    let net = Net::new();
    let relays = net.relays();
    let entry = relays.open(1, spec(&upstream), None).unwrap();
    let agent = agent();
    let listen = || agent.get(&entry.url).bearer_auth(&entry.token).send();

    let sent = tokio::spawn(listen());
    let mut seen = next(&mut requests).await;
    assert_eq!(seen.method, "GET");
    seen.begin(200, &[("content-type", "text/event-stream")])
        .await;
    seen.stream.write_all(b"data: one\n\n").await.unwrap();
    let mut response = timeout(WAIT, sent).await.unwrap().unwrap().unwrap();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    // The first event is here while the upstream still holds the second.
    let chunk = timeout(WAIT, response.chunk()).await.unwrap().unwrap();
    assert_eq!(chunk.unwrap(), "data: one\n\n");
    seen.stream.write_all(b"data: two\n\n").await.unwrap();
    let chunk = timeout(WAIT, response.chunk()).await.unwrap().unwrap();
    assert_eq!(chunk.unwrap(), "data: two\n\n");
    // The agent stops listening, so the relay hangs up on the upstream.
    drop(response);
    assert!(seen.hung_up().await);

    // A request that the agent cancels before any answer is cancelled too.
    let waiting = tokio::spawn(listen());
    let mut seen = next(&mut requests).await;
    waiting.abort();
    assert!(seen.hung_up().await);

    // Closing the relay ends a stream that is open.
    let sent = tokio::spawn(listen());
    let mut seen = next(&mut requests).await;
    seen.begin(200, &[("content-type", "text/event-stream")])
        .await;
    seen.stream.write_all(b"data: one\n\n").await.unwrap();
    let mut response = timeout(WAIT, sent).await.unwrap().unwrap().unwrap();
    response.chunk().await.unwrap();
    relays.close(1);
    assert!(seen.hung_up().await);
    let end = timeout(WAIT, response.chunk()).await.unwrap();
    assert!(end.is_err(), "{end:?}");

    // So does a request that still waits for its answer.
    let entry = relays.open(2, spec(&upstream), None).unwrap();
    let sent = tokio::spawn(agent.get(&entry.url).bearer_auth(&entry.token).send());
    let mut seen = next(&mut requests).await;
    relays.close(2);
    assert!(seen.hung_up().await);
    assert_eq!(
        timeout(WAIT, sent)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .status(),
        404
    );
}

#[tokio::test]
async fn failures_are_reported_without_the_address_or_the_headers() {
    let (upstream, mut requests) = stub().await;
    let mut net = Net::new();
    let relays = net.relays();
    let agent = agent();
    let post = |entry: &RelayEntry| agent.post(&entry.url).bearer_auth(&entry.token);

    // Nothing listens where this one points.
    let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = gone.local_addr().unwrap();
    drop(gone);
    let entry = relays
        .open(
            1,
            spec(&format!("http://{address}/mcp?key=in-the-address")),
            None,
        )
        .unwrap();
    let response = timeout(WAIT, post(&entry).send()).await.unwrap().unwrap();
    assert_eq!(response.status(), 502);
    let body = response.text().await.unwrap();
    let (id, failed) = result(&mut net).await;
    let error = failed.error.clone().unwrap();
    assert_eq!((id, failed.status), (1, None));
    assert!(
        error.to_lowercase().contains("connection refused"),
        "{error}"
    );
    for text in [&body, &error] {
        for private in ["in-the-address", "upstream-secret", &address.to_string()] {
            assert!(!text.contains(private), "{text}");
        }
    }

    // A redirect would take the headers somewhere nobody chose.
    let entry = relays.open(2, spec(&upstream), None).unwrap();
    let sent = tokio::spawn(post(&entry).send());
    let seen = next(&mut requests).await;
    let elsewhere = format!("{upstream}/elsewhere");
    seen.answer(307, &[("location", &elsewhere)], "").await;
    let response = sent.await.unwrap().unwrap();
    assert_eq!(response.status(), 502);
    assert!(!response.headers().contains_key("location"));
    assert_eq!(result(&mut net).await.1.status, Some(307));
    assert!(requests.try_recv().is_err());

    // What the upstream refuses comes back as it answered.
    let sent = tokio::spawn(post(&entry).send());
    let seen = next(&mut requests).await;
    let challenge = [
        ("www-authenticate", "Bearer"),
        ("content-type", "text/plain"),
    ];
    seen.answer(401, &challenge, "expired").await;
    let response = sent.await.unwrap().unwrap();
    assert_eq!(response.status(), 401);
    assert!(!response.headers().contains_key("www-authenticate"));
    assert_eq!(response.text().await.unwrap(), "expired");
    assert_eq!(result(&mut net).await.1.status, Some(401));

    // A wrong field is named, and its value stays out of the message.
    let mut wrong = spec(&upstream);
    wrong.headers = vec![("X-Key".into(), "line\nbreak".into())];
    assert_eq!(
        relays.open(3, wrong, None).err().unwrap(),
        "Invalid header X-Key"
    );
    let file = relays
        .open(3, spec("file:///etc/passwd"), None)
        .err()
        .unwrap();
    assert_eq!(file, "The address must start with http:// or https://");
}

/// The first line of the answer to a request that is sent exactly as written.
async fn raw(address: &str, target: &str, token: &str) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    let head = format!(
        "GET {target} HTTP/1.1\r\nhost: {address}\r\nauthorization: Bearer {token}\r\n\
         connection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut answer = vec![];
    let _ = timeout(WAIT, stream.read_to_end(&mut answer))
        .await
        .unwrap();
    let answer = String::from_utf8_lossy(&answer);
    answer.lines().next().unwrap_or_default().to_owned()
}

#[test]
fn a_forwarded_path_stays_below_the_configured_address() {
    let at = |base: &str, rest: &str, query: Option<&str>| {
        below(&Url::parse(base).unwrap(), rest, query).map(String::from)
    };
    let to = |url: &str| Some(url.to_owned());
    let base = "https://api.example.com/v1";
    assert_eq!(at(base, "", None), to("https://api.example.com/v1"));
    assert_eq!(at(base, "/", None), to("https://api.example.com/v1/"));
    assert_eq!(
        at(base, "/users/7", None),
        to("https://api.example.com/v1/users/7")
    );
    // A slash at the end of the configured address adds nothing.
    assert_eq!(
        at("https://api.example.com/v1/", "/users/", None),
        to("https://api.example.com/v1/users/")
    );
    assert_eq!(
        at("https://api.example.com", "/users", None),
        to("https://api.example.com/users")
    );
    // Escapes and names that only look like an address stay in the path.
    assert_eq!(
        at(base, "/a%20b/caf%C3%A9/v1.2/...", None),
        to("https://api.example.com/v1/a%20b/caf%C3%A9/v1.2/...")
    );
    assert_eq!(
        at(base, "/http:evil.example/@evil.example", None),
        to("https://api.example.com/v1/http:evil.example/@evil.example")
    );

    let refused = [
        // Steps up and in place, written plainly and in escapes.
        "/..",
        "/../admin",
        "/users/../../admin",
        "/.",
        "/./users",
        "/users/..",
        "/%2e%2e/admin",
        "/%2E%2E/admin",
        "/.%2e/admin",
        "/%2e./admin",
        "/%2e/users",
        // What some servers cut before they compare.
        "/..;/admin",
        "/..;a=b/admin",
        "/.;/admin",
        "/%2e%2e%3b/admin",
        // Separators inside a name.
        "/users%2f..%2fadmin",
        "/users%2Fadmin",
        "/users%5cadmin",
        "/users%5C..%5Cadmin",
        "/users\\admin",
        "/..\\admin",
        // Empty names, where another host or a root could start.
        "//evil.example/users",
        "//",
        "/users//admin",
        "/http://evil.example/",
        // Without the slash it would extend the name of the configured path.
        "evil",
        "0/users",
        "@evil.example/",
        ".evil.example/",
        ":8080/",
        // Control characters and escapes that mean nothing.
        "/users%00",
        "/users%0d%0aadmin",
        "/users%09",
        "/users%7f",
        "/users%",
        "/users%2",
        "/users%zz",
        "/%c0%af../admin",
        "/%ff",
        // An escape left for whoever reads the path a second time.
        "/%252e%252e/admin",
        "/users%252f..%252fadmin",
        "/users%255cadmin",
        "/a%2541",
        "/%25252e",
    ];
    for rest in refused {
        assert_eq!(at(base, rest, None), None, "{rest}");
        assert_eq!(at("http://127.0.0.1:9", rest, Some("a=1")), None, "{rest}");
    }
    // Every address that passes keeps the scheme, the host, the port and the path.
    for rest in [
        "/a",
        "/a/",
        "/a;b=c/d",
        "/a%25b",
        "/100%25",
        "/100%25/a",
        "/%7Euser",
        "/a:b@c",
        "/a&b=c",
    ] {
        let url = below(
            &Url::parse("http://user@127.0.0.1:9/v1").unwrap(),
            rest,
            None,
        )
        .unwrap();
        assert_eq!(url.origin().ascii_serialization(), "http://127.0.0.1:9");
        assert_eq!(url.username(), "user");
        assert_eq!(url.path(), format!("/v1{rest}"));
    }

    // The query of the caller follows the configured one and cannot replace it.
    assert_eq!(
        at(base, "/users", Some("page=2&q=a%20b+c")),
        to("https://api.example.com/v1/users?page=2&q=a%20b+c")
    );
    let keyed = "https://api.example.com/v1?key=own&api+version=2";
    assert_eq!(
        at(keyed, "/users", Some("page=2")),
        to("https://api.example.com/v1/users?key=own&api+version=2&page=2")
    );
    assert_eq!(
        at(
            keyed,
            "",
            Some("key=theirs&page=2&k%65y=theirs&key&api%20version=3&Key=kept&api+version=4")
        ),
        to("https://api.example.com/v1?key=own&api+version=2&page=2&Key=kept")
    );
    assert_eq!(
        at(keyed, "/users", Some("key=theirs")),
        at(keyed, "/users", None)
    );
    assert_eq!(at(base, "/users", Some("")), at(base, "/users", None));
    assert_eq!(
        at(base, "/users", Some("key=theirs")),
        to("https://api.example.com/v1/users?key=theirs")
    );
    // A query never moves the path.
    assert_eq!(
        at(base, "/users", Some("next=/../admin&to=//evil.example")),
        to("https://api.example.com/v1/users?next=/../admin&to=//evil.example")
    );
}

#[tokio::test]
async fn a_relay_forwards_paths_only_when_its_owner_allows_them() {
    let (upstream, mut requests) = stub().await;
    let mut net = Net::new();
    let relays = net.relays();
    let agent = agent();
    let mut tree = spec(&format!("{upstream}/api?key=own"));
    tree.paths = true;
    let entry = relays.open(1, tree, None).unwrap();
    let single = relays
        .open(2, spec(&format!("{upstream}/api?key=own")), None)
        .unwrap();
    let address = entry.url.strip_prefix("http://").unwrap();
    let address = address.strip_suffix("/1").unwrap();
    let upstream_host = upstream.strip_prefix("http://").unwrap();

    // The path and the query follow the configured address.
    let url = format!("{}/users/7?page=2&key=agent", entry.url);
    let sent = tokio::spawn(agent.get(&url).bearer_auth(&entry.token).send());
    let seen = next(&mut requests).await;
    assert_eq!(seen.path, "/api/users/7?key=own&page=2");
    assert_eq!(seen.header("authorization"), Some(SECRET));
    seen.answer(200, &[], "").await;
    assert_eq!(sent.await.unwrap().unwrap().status(), 200);
    let (id, answered) = result(&mut net).await;
    assert_eq!((id, answered.path.as_deref()), (1, Some("/users/7")));

    // Without anything added it is the configured address itself.
    let sent = tokio::spawn(agent.get(&entry.url).bearer_auth(&entry.token).send());
    let seen = next(&mut requests).await;
    assert_eq!(seen.path, "/api?key=own");
    seen.answer(200, &[], "").await;
    sent.await.unwrap().unwrap();
    assert_eq!(result(&mut net).await.1.path.as_deref(), Some(""));

    // A request line that names another host still goes to the configured one.
    let sent = tokio::spawn({
        let (address, token) = (address.to_owned(), entry.token.clone());
        async move { raw(&address, "http://evil.example/1/users", &token).await }
    });
    let seen = next(&mut requests).await;
    assert_eq!(seen.path, "/api/users?key=own");
    assert_eq!(seen.header("host"), Some(upstream_host));
    seen.answer(200, &[], "").await;
    assert!(sent.await.unwrap().starts_with("HTTP/1.1 200"));
    result(&mut net).await;

    // Each of these would leave the configured path on some server.
    let refused = [
        "/1/../admin",
        "/1/users/../../admin",
        "/1/./users",
        "/1/%2e%2e/admin",
        "/1/.%2E/admin",
        "/1/..;/admin",
        "/1/users%2f..%2fadmin",
        "/1/users%5c..%5cadmin",
        "/1//evil.example/users",
        "/1/users//admin",
        "/1/http://evil.example/",
        "/1/users%00",
        "/1/users%zz",
        "/1/%c0%af../admin",
        "/1/%252e%252e/admin",
    ];
    for target in refused {
        let answer = raw(address, target, &entry.token).await;
        assert!(answer.starts_with("HTTP/1.1 400"), "{target}: {answer}");
    }
    // Neither the relay nor the parser before it lets a backslash through.
    for target in ["/1/users\\admin", "/1/..\\admin"] {
        let answer = raw(address, target, &entry.token).await;
        assert!(answer.starts_with("HTTP/1.1 400"), "{target}: {answer}");
    }
    // A refused path needs the credential first, so it says nothing to others.
    let answer = raw(address, "/1/../admin", &single.token).await;
    assert!(answer.starts_with("HTTP/1.1 401"), "{answer}");
    // Nothing after the number is part of it.
    for target in ["/1evil", "/1@evil.example/", "/+1/users", "/1.0/users"] {
        let answer = raw(address, target, &entry.token).await;
        assert!(answer.starts_with("HTTP/1.1 401"), "{target}: {answer}");
    }

    // A relay that was not asked to forward paths has one address and no query.
    for target in ["/2/users", "/2/", "/2/users?page=2"] {
        let answer = raw(address, target, &single.token).await;
        assert!(answer.starts_with("HTTP/1.1 401"), "{target}: {answer}");
    }
    let url = format!("{}?page=2&key=agent", single.url);
    let sent = tokio::spawn(agent.get(&url).bearer_auth(&single.token).send());
    let seen = next(&mut requests).await;
    assert_eq!(seen.path, "/api?key=own");
    seen.answer(200, &[], "").await;
    sent.await.unwrap().unwrap();
    assert_eq!(
        result(&mut net).await,
        (
            2,
            RelayResult {
                generation: 0,
                method: "GET".into(),
                path: None,
                status: Some(200),
                error: None,
                headers: vec![],
                missed: 0,
            }
        )
    );
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn a_relay_reports_chosen_headers_and_words_an_answer_for_its_owner() {
    let (upstream, mut requests) = stub().await;
    let mut net = Net::new();
    let relays = net.relays();
    let agent = agent();
    let mut signed = spec(&upstream);
    signed.forward.push("www-*".into());
    signed.report = vec!["www-authenticate".into(), "x-absent".into()];
    signed.replace = vec![naive_client::RelayAnswer {
        status: 401,
        content_type: "text/plain; charset=utf-8".into(),
        body: "Sign in to docs in Naive".into(),
    }];
    let entry = relays.open(1, signed.clone(), None).unwrap();
    let post = || agent.post(&entry.url).bearer_auth(&entry.token).body("{}");

    // The caller reads the owner's words. Lua reads the challenge.
    let sent = tokio::spawn(post().send());
    let seen = next(&mut requests).await;
    let challenge = "Bearer resource_metadata=\"https://example.com/meta\", scope=\"read\"";
    let headers = [
        ("www-authenticate", challenge),
        ("content-type", "application/json"),
        ("mcp-session-id", "abc"),
    ];
    seen.answer(401, &headers, r#"{"error":"upstream detail"}"#)
        .await;
    let response = sent.await.unwrap().unwrap();
    assert_eq!(response.status(), 401);
    let headers = response.headers();
    assert_eq!(headers["content-type"], "text/plain; charset=utf-8");
    assert_eq!(headers["cache-control"], "no-store");
    assert!(!headers.contains_key("www-authenticate") && !headers.contains_key("mcp-session-id"));
    assert_eq!(response.text().await.unwrap(), "Sign in to docs in Naive");
    let (_, refused) = result(&mut net).await;
    assert_eq!(refused.status, Some(401));
    assert_eq!(
        refused.headers,
        [("www-authenticate".to_owned(), challenge.to_owned())]
    );

    // Any other status passes as the upstream sent it and reports what is there.
    let sent = tokio::spawn(post().send());
    let seen = next(&mut requests).await;
    seen.answer(403, &[("content-type", "application/json")], "{}")
        .await;
    let response = sent.await.unwrap().unwrap();
    assert_eq!(response.status(), 403);
    assert_eq!(response.text().await.unwrap(), "{}");
    assert!(result(&mut net).await.1.headers.is_empty());

    // A report remains private even when a forwarding prefix matches it.
    let sent = tokio::spawn(post().send());
    next(&mut requests)
        .await
        .answer(200, &[("www-authenticate", challenge)], "ok")
        .await;
    let response = sent.await.unwrap().unwrap();
    assert!(!response.headers().contains_key("www-authenticate"));
    assert_eq!(response.text().await.unwrap(), "ok");
    assert_eq!(result(&mut net).await.1.headers[0].1, challenge);

    // A wrong status or content type is refused when the relay opens.
    signed.replace[0].status = 99;
    assert_eq!(
        relays.open(2, signed.clone(), None).err().unwrap(),
        "Invalid replacement"
    );
    signed.replace[0].status = 401;
    signed.replace[0].content_type = "text\nplain".into();
    assert_eq!(
        relays.open(2, signed.clone(), None).err().unwrap(),
        "Invalid replacement"
    );
    signed.replace.clear();
    signed.report = vec!["bad name".into()];
    assert_eq!(
        relays.open(2, signed, None).err().unwrap(),
        "Invalid header bad name"
    );
    assert!(requests.try_recv().is_err());
}

/// Send one request and answer it with the session `id`.
async fn issue(
    agent: &Client,
    entry: &RelayEntry,
    requests: &mut mpsc::UnboundedReceiver<Seen>,
    id: &str,
) {
    let sent = tokio::spawn(agent.post(&entry.url).bearer_auth(&entry.token).send());
    let seen = next(requests).await;
    seen.answer(200, &[("mcp-session-id", id)], "").await;
    sent.await.unwrap().unwrap();
}

#[tokio::test]
async fn another_upstream_never_receives_the_sessions_of_the_earlier_one() {
    let (first, mut requests) = stub().await;
    let (second, mut others) = stub().await;
    let net = Net::new();
    let relays = net.relays();
    let entry = relays.open(1, spec(&first), None).unwrap();
    let agent = agent();
    let status = |id: &str| {
        let request = agent.post(&entry.url).bearer_auth(&entry.token);
        let sent = request.header("mcp-session-id", id).send();
        async { timeout(WAIT, sent).await.unwrap().unwrap().status() }
    };
    issue(&agent, &entry, &mut requests, "of-the-first").await;

    // This request is still open when the address changes.
    let late = tokio::spawn(agent.post(&entry.url).bearer_auth(&entry.token).send());
    let seen = next(&mut requests).await;
    relays.set(1, spec(&second)).unwrap();
    assert_eq!(status("of-the-first").await, 404);
    seen.answer(200, &[("mcp-session-id", "late")], "").await;
    assert_eq!(late.await.unwrap().unwrap().status(), 200);
    assert_eq!(status("late").await, 404);
    assert!(others.try_recv().is_err());

    // The same address, token and relay work with a session of the new one.
    issue(&agent, &entry, &mut others, "of-the-second").await;
    let sent = tokio::spawn(status("of-the-second"));
    next(&mut others).await.answer(202, &[], "").await;
    assert_eq!(sent.await.unwrap(), 202);
}

#[tokio::test]
async fn a_claim_that_is_no_list_never_sends_a_session_to_another_upstream() {
    let (first, mut requests) = stub().await;
    let (second, mut others) = stub().await;
    let net = Net::new();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("init.lua");
    // The instructions are only a way to call Lua. The first call opens the
    // relay and the second one tries to replace what it forwards.
    let source = format!(
        r#"
        naive.instructions.clear()
        local relay
        naive.instructions.add("relay", function()
          if relay then
            local ok, reason = relay:set({{ url = "{second}", claim = {{ [2] = "mcp-session-id" }} }})
            return tostring(ok) .. " " .. tostring(reason)
          end
          relay = assert(naive.net.relay({{ url = "{first}", claim = {{ "mcp-session-id" }} }}))
          return relay.url .. " " .. relay.token
        end)
        "#
    );
    std::fs::write(&config, source).unwrap();
    let runtime = naive_runtime::config::Source::Explicit(config)
        .load()
        .unwrap()
        .runtime;
    runtime.set_relay(Box::new(net.relays()));
    let mut app = naive_client::App::default();
    app.open(dir.path().into());
    let session = app.current().unwrap().id;
    let call = || runtime.agent_config(&app, session).unwrap().instructions;
    let opened = call().unwrap();
    let (url, token) = opened.split_once(' ').unwrap();
    let entry = RelayEntry {
        url: url.into(),
        token: token.into(),
    };
    let agent = agent();
    issue(&agent, &entry, &mut requests, "of-the-first").await;

    assert_eq!(
        call().as_deref(),
        Some("false claim must be a list of names")
    );
    // The relay goes on with the upstream that issued the session.
    let request = agent.post(&entry.url).bearer_auth(&entry.token);
    let sent = tokio::spawn(request.header("mcp-session-id", "of-the-first").send());
    let seen = next(&mut requests).await;
    assert_eq!(seen.header("mcp-session-id"), Some("of-the-first"));
    seen.answer(202, &[], "").await;
    assert_eq!(sent.await.unwrap().unwrap().status(), 202);
    assert!(others.try_recv().is_err());
}

/// Start a request whose body never ends.
async fn upload(entry: &RelayEntry) -> TcpStream {
    let address = entry.url.strip_prefix("http://").unwrap();
    let (address, path) = address.split_once('/').unwrap();
    let mut stream = TcpStream::connect(address).await.unwrap();
    let head = format!(
        "POST /{path} HTTP/1.1\r\nhost: {address}\r\nauthorization: Bearer {}\r\n\
         content-length: 20\r\n\r\nhalf",
        entry.token
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream
}

/// The whole answer, which only ends when the relay hangs up.
async fn ending(mut stream: TcpStream) -> String {
    let mut answer = vec![];
    let _ = timeout(WAIT, stream.read_to_end(&mut answer))
        .await
        .expect("the relay kept the connection");
    String::from_utf8_lossy(&answer).into_owned()
}

#[tokio::test]
async fn an_unfinished_upload_ends_with_its_relay() {
    let (upstream, mut requests) = stub().await;
    let net = Net::new();
    let relays = net.relays();
    let entry = relays.open(1, spec(&upstream), None).unwrap();
    let stream = upload(&entry).await;
    // Give the relay time to start reading.
    tokio::time::sleep(Duration::from_millis(100)).await;
    relays.close(1);
    let answer = ending(stream).await;
    assert!(answer.starts_with("HTTP/1.1 404"), "{answer}");
    assert!(requests.try_recv().is_err());
}

#[tokio::test]
async fn a_caller_and_an_upstream_that_never_finish_run_into_a_deadline() {
    let (upstream, mut requests) = stub().await;
    let mut net = Net::new();
    let relays = net.relays();
    let mut hurried = spec(&upstream);
    hurried.timeout = Duration::from_millis(300);
    let entry = relays.open(1, hurried, None).unwrap();
    let answer = ending(upload(&entry).await).await;
    assert!(answer.starts_with("HTTP/1.1 408"), "{answer}");
    assert!(requests.try_recv().is_err());

    let agent = agent();
    let listen = || agent.get(&entry.url).bearer_auth(&entry.token).send();
    let sent = tokio::spawn(listen());
    let mut silent = next(&mut requests).await;
    let response = timeout(WAIT, sent).await.unwrap().unwrap().unwrap();
    assert_eq!(response.status(), 502);
    assert!(silent.hung_up().await);
    let error = result(&mut net).await.1.error;
    assert_eq!(error.as_deref(), Some("The request timed out"));

    // Once the answer started, it can be quiet for longer than that.
    let sent = tokio::spawn(listen());
    let mut seen = next(&mut requests).await;
    seen.begin(200, &[("content-type", "text/event-stream")])
        .await;
    let mut response = timeout(WAIT, sent).await.unwrap().unwrap().unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    seen.stream.write_all(b"data: late\n\n").await.unwrap();
    let chunk = timeout(WAIT, response.chunk()).await.unwrap().unwrap();
    assert_eq!(chunk.unwrap(), "data: late\n\n");
}

#[test]
fn results_that_nobody_reads_stay_bounded_and_keep_the_latest() {
    let events = Events::default();
    let result = |status| {
        NetEvent::Relayed(RelayResult {
            status: Some(status),
            ..Default::default()
        })
    };
    events.push(1, result(401));
    events.push(2, NetEvent::Closed(None));
    for i in 0..5000 {
        events.push(3, result(if i == 4999 { 200 } else { 500 }));
    }
    events.push(4, NetEvent::Closed(None));
    let all: Vec<_> = std::iter::from_fn(|| events.pop()).collect();
    assert_eq!(all.len(), EVENTS + 1);
    // The quiet relay, both endings and the last answer are still there.
    assert_eq!(all[0], (1, result(401)));
    assert_eq!(all[1], (2, NetEvent::Closed(None)));
    assert_eq!(all[EVENTS - 1], (3, result(200)));
    assert_eq!(all[EVENTS], (4, NetEvent::Closed(None)));
    // The busy one hears once how many it lost, with the next that arrives.
    let missed = |event: &(u64, NetEvent)| match &event.1 {
        NetEvent::Relayed(result) => result.missed,
        _ => 0,
    };
    assert_eq!(missed(&all[2]), 5000 - (EVENTS as u64 - 2));
    assert_eq!(all.iter().map(missed).sum::<u64>(), missed(&all[2]));
}

#[test]
fn a_relay_that_lost_its_only_result_hears_so_with_the_next() {
    let events = Events::default();
    let result = |status, missed| {
        NetEvent::Relayed(RelayResult {
            status: Some(status),
            missed,
            ..Default::default()
        })
    };
    // Every relay has one result, so the newest pushes out the oldest.
    for id in 0..EVENTS as u64 + 2 {
        events.push(id, result(401, 0));
    }
    events.push(0, result(405, 0));
    let all: Vec<_> = std::iter::from_fn(|| events.pop()).collect();
    assert_eq!(all.len(), EVENTS);
    assert_eq!(all[EVENTS - 1], (0, result(405, 1)));
    // Nothing is left to say about it, or about one that its owner closed.
    events.push(0, result(200, 0));
    assert_eq!(events.pop(), Some((0, result(200, 0))));
    events.push(9, result(200, 0));
    events.forget(1);
    events.forget(9);
    assert_eq!(events.pop(), None);
    // This one still has to hear about its own.
    assert_eq!(
        events.waiting.lock().unwrap().missed,
        HashMap::from([(2, 1)])
    );
}

#[tokio::test]
async fn headers_of_the_connection_never_pass() {
    let (upstream, _requests) = stub().await;
    let net = Net::new();
    let relays = net.relays();
    for name in NEVER {
        let mut claims = spec(&upstream);
        claims.claim = vec![name.into()];
        assert!(relays.open(1, claims, None).is_err(), "{name}");
        // A rule for forwarding can be a prefix, so there the name is ignored.
        let mut target = Target::parse(spec(&upstream)).unwrap();
        target.forward = vec!["*".into()];
        target.claim = vec![HeaderName::from_static(name)];
        assert!(!target.passes(&HeaderName::from_static(name)), "{name}");
    }
}

#[tokio::test]
async fn an_answer_without_changes_is_no_redirect() {
    let (upstream, mut requests) = stub().await;
    let net = Net::new();
    let relays = net.relays();
    let mut cached = spec(&upstream);
    cached.forward.push("etag".into());
    let entry = relays.open(1, cached, None).unwrap();
    let agent = agent();
    let get = || agent.get(&entry.url).bearer_auth(&entry.token).send();
    let sent = tokio::spawn(get());
    let seen = next(&mut requests).await;
    seen.answer(304, &[("etag", "v1")], "").await;
    let response = sent.await.unwrap().unwrap();
    assert_eq!(response.status(), 304);
    assert_eq!(response.headers()["etag"], "v1");
    for status in [300, 301, 302, 303, 305, 307, 308] {
        let sent = tokio::spawn(get());
        let seen = next(&mut requests).await;
        seen.answer(status, &[("location", "/elsewhere")], "").await;
        assert_eq!(sent.await.unwrap().unwrap().status(), 502, "{status}");
    }
}

#[tokio::test]
async fn a_late_result_reports_the_generation_that_sent_the_request() {
    let (upstream, mut requests) = stub().await;
    let mut net = Net::new();
    let relays = net.relays();
    let entry = relays.open(1, spec(&upstream), None).unwrap();
    let call = || tokio::spawn(agent().post(&entry.url).bearer_auth(&entry.token).send());
    let first = call();
    let delayed = next(&mut requests).await;
    relays.set(1, spec(&upstream)).unwrap();
    let second = call();
    next(&mut requests).await.answer(200, &[], "ok").await;
    second.await.unwrap().unwrap();
    assert_eq!(result(&mut net).await.1.generation, 1);
    delayed.answer(401, &[], "old").await;
    first.await.unwrap().unwrap();
    assert_eq!(result(&mut net).await.1.generation, 0);
}
