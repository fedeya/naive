use super::*;
use crate::net::Net;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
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
        headers: vec![
            ("Authorization".into(), SECRET.into()),
            ("X-Team".into(), "docs".into()),
        ],
        forward: list(&["accept", "content-type", "last-event-id", "mcp-*"]),
        methods: list(&["GET", "POST", "DELETE"]),
        claim: list(&["mcp-session-id"]),
        max_bytes: 64,
        session: None,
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
        .open(7, spec(&format!("{upstream}/mcp?team=a")))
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
        method: "POST".into(),
        status: Some(200),
        error: None,
    };
    assert_eq!(result(&mut net).await, (7, answered));
}

#[tokio::test]
async fn refused_requests_never_reach_the_upstream() {
    let (upstream, mut requests) = stub().await;
    let mut net = Net::new();
    let relays = net.relays();
    let entry = relays.open(1, spec(&upstream)).unwrap();
    let other = relays.open(2, spec(&upstream)).unwrap();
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
    let mut bound = spec(&upstream);
    bound.session = Some(4);
    let entry = relays.open(3, bound).unwrap();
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
    let first = relays.open(1, spec(&upstream)).unwrap();
    let second = relays.open(2, spec(&upstream)).unwrap();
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
    let entry = relays.open(1, spec(&upstream)).unwrap();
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
    let entry = relays.open(2, spec(&upstream)).unwrap();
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
        .open(1, spec(&format!("http://{address}/mcp?key=in-the-address")))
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
    let entry = relays.open(2, spec(&upstream)).unwrap();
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
    assert_eq!(relays.open(3, wrong).err().unwrap(), "Invalid header X-Key");
    let file = relays.open(3, spec("file:///etc/passwd")).err().unwrap();
    assert_eq!(file, "The address must start with http:// or https://");
}
