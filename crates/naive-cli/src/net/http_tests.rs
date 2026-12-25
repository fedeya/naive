use super::super::Net;
use super::*;
use naive_client::NetRequest;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
};

/// Answer each connection with the next reply and hand over what it asked.
async fn serve(replies: Vec<String>) -> (String, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (send, asked) = mpsc::unbounded_channel();
    let base = address.clone();
    tokio::spawn(async move {
        for reply in replies {
            let (mut stream, _) = listener.accept().await.unwrap();
            send.send(read(&mut stream).await).unwrap();
            let reply = reply.replace("BASE", &base);
            stream.write_all(reply.as_bytes()).await.unwrap();
        }
        // Keep the address, but never answer again.
        std::future::pending::<()>().await;
        drop(listener);
    });
    (address, asked)
}

/// Headers and a body of the announced length.
async fn read(stream: &mut TcpStream) -> String {
    let mut text = String::new();
    loop {
        let mut chunk = [0; 4096];
        let size = stream.read(&mut chunk).await.unwrap();
        text.push_str(std::str::from_utf8(&chunk[..size]).unwrap());
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |n| n.parse().unwrap());
        if body.len() >= length {
            return text;
        }
    }
}

fn reply(status: &str, headers: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
        body.len()
    )
}

fn get(url: impl Into<String>) -> HttpSpec {
    HttpSpec {
        method: "GET".into(),
        url: url.into(),
        headers: vec![],
        body: None,
        timeout: Duration::from_secs(10),
        redirect: true,
        stream: false,
        max_bytes: 1024,
        keep_alive: false,
    }
}

async fn fetch(spec: HttpSpec) -> HttpResult {
    let mut net = Net::new();
    net.apply(NetRequest::Http(1, spec));
    match net.next().await {
        (1, NetEvent::Done(result)) => {
            assert!(net.live.is_empty());
            result
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn a_request_carries_its_method_headers_and_bytes() {
    let created = reply("201 Created", "X-Tag: a\r\nX-Tag: b\r\n", "{\"ok\":true}");
    let (base, mut asked) = serve(vec![created]).await;
    let mut spec = get(format!("{base}/tasks?q=1"));
    spec.method = "POST".into();
    spec.headers = vec![("Authorization".into(), b"secret".to_vec())];
    spec.body = Some(b"title".to_vec());
    let result = fetch(spec).await;
    assert_eq!(result.error, None);
    assert_eq!(result.body, b"{\"ok\":true}");
    let head = result.head.unwrap();
    assert_eq!((head.status, head.url), (201, format!("{base}/tasks?q=1")));
    assert!(head.headers.contains(&("x-tag".into(), b"a, b".to_vec())));
    let asked = asked.recv().await.unwrap();
    assert!(asked.starts_with("POST /tasks?q=1 HTTP/1.1\r\n"), "{asked}");
    assert!(asked.contains("authorization: secret\r\n"), "{asked}");
    assert!(asked.contains("user-agent: naive/"), "{asked}");
    assert!(asked.ends_with("\r\n\r\ntitle"), "{asked}");
}

#[tokio::test]
async fn a_failing_status_is_still_a_response() {
    let (base, _asked) = serve(vec![reply("404 Not Found", "", "no such task")]).await;
    let result = fetch(get(base)).await;
    assert_eq!(
        (result.error, &result.body[..]),
        (None, &b"no such task"[..])
    );
    assert_eq!(result.head.unwrap().status, 404);
}

#[tokio::test]
async fn redirects_drop_credentials_on_another_host_and_can_stay_visible() {
    let (other, mut there) = serve(vec![reply("200 OK", "", "end")]).await;
    let moved = reply("302 Found", &format!("Location: {other}/end\r\n"), "");
    let (base, mut here) = serve(vec![moved.clone(), moved]).await;
    let mut spec = get(format!("{base}/start?token=hidden"));
    spec.headers = vec![("Authorization".into(), b"secret".to_vec())];
    let result = fetch(spec.clone()).await;
    assert_eq!(result.body, b"end");
    assert_eq!(result.head.unwrap().url, format!("{other}/end"));
    assert!(here.recv().await.unwrap().contains("secret"));
    let asked = there.recv().await.unwrap();
    assert!(
        !asked.contains("secret") && !asked.contains("hidden"),
        "{asked}"
    );

    spec.redirect = false;
    let head = fetch(spec).await.head.unwrap();
    assert_eq!(head.status, 302);
    let location = ("location".to_owned(), format!("{other}/end").into_bytes());
    assert!(head.headers.contains(&location));
}

#[tokio::test]
async fn a_loop_of_redirects_ends() {
    let again = reply("302 Found", "Location: BASE/again\r\n", "");
    let (base, _asked) = serve(vec![again; REDIRECTS + 2]).await;
    let error = fetch(get(base)).await.error.unwrap();
    assert!(error.contains("Too many redirects"), "{error}");
}

#[tokio::test]
async fn a_large_body_is_refused_with_and_without_a_length() {
    let body = "x".repeat(2000);
    let unknown = format!("HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}");
    let (base, _asked) = serve(vec![reply("200 OK", "", &body), unknown]).await;
    for _ in 0..2 {
        let result = fetch(get(&*base)).await;
        let error = "The response is larger than 1024 bytes";
        assert_eq!(result.error.as_deref(), Some(error));
        assert!(result.body.is_empty() && result.head.is_some());
    }
}

#[tokio::test]
async fn failures_explain_the_cause_without_the_address() {
    let error = fetch(get("http://127.0.0.1:1/?token=hidden")).await.error;
    let error = error.unwrap();
    assert!(error.contains("refused"), "{error}");
    assert!(!error.contains("hidden"), "{error}");

    let (base, _asked) = serve(vec![]).await;
    let mut spec = get(base);
    spec.timeout = Duration::from_millis(50);
    let result = fetch(spec).await;
    assert_eq!(result.error.as_deref(), Some("The request timed out"));

    let mut spec = get("http://127.0.0.1:1");
    spec.headers = vec![("X-Bad".into(), b"a\r\nInjected: b".to_vec())];
    let error = fetch(spec).await.error.unwrap();
    assert!(!error.contains("Injected"), "{error}");
}

#[tokio::test]
async fn a_stream_reports_each_part_and_outlives_the_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (next, mut wait) = mpsc::unbounded_channel::<()>();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        read(&mut stream).await;
        let head = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\ndata: 1\n\n";
        stream.write_all(head).await.unwrap();
        wait.recv().await.unwrap();
        stream.write_all(b"data: 2\n\n").await.unwrap();
        wait.recv().await;
    });
    let mut net = Net::new();
    let mut spec = get(base);
    spec.stream = true;
    spec.timeout = Duration::from_millis(300);
    net.apply(NetRequest::Http(1, spec));
    let (1, NetEvent::Head(head)) = net.next().await else {
        panic!()
    };
    assert_eq!(head.status, 200);
    let part = |text: &str| (1, NetEvent::Data(text.into()));
    assert_eq!(net.next().await, part("data: 1\n\n"));
    tokio::time::sleep(Duration::from_millis(400)).await;
    next.send(()).unwrap();
    assert_eq!(net.next().await, part("data: 2\n\n"));
    net.apply(NetRequest::Close(1));
    let (1, NetEvent::Done(result)) = net.next().await else {
        panic!()
    };
    assert_eq!(result.error.as_deref(), Some("Cancelled"));
    assert!(net.live.is_empty());
}
