//! A local HTTP address that forwards to one upstream and adds its headers.
//! Whoever calls it holds a credential of the relay, never one of the
//! upstream. Bodies pass through as they arrive and never enter Lua.
//! Requests go to one address, or below it when the owner allows paths.
use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    error::Error,
    future::Future,
    net::{Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::{Arc, Mutex, Weak},
    task::{Context, Poll},
};

use http_body_util::{BodyExt, Either, Full, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Body, Bytes, Frame, Incoming, SizeHint},
    header::{self, HeaderMap, HeaderName, HeaderValue},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use naive_client::{NetEvent, Relay, RelayEntry, RelayResult, RelaySpec};
use reqwest::{Client, Url};
use tokio::{
    net::TcpListener,
    sync::{OnceCell, Semaphore, mpsc, oneshot, watch},
};

use super::{
    Report, Reports,
    http::{client, describe},
};

/// A caller that opens more connections than this waits for one to close.
const CONNECTIONS: usize = 256;
/// The values kept for each claimed header. An older one has to start again.
const CLAIMS: usize = 64;
/// These describe one connection or belong to the relay itself.
const NEVER: [&str; 10] = [
    "authorization",
    "proxy-authorization",
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
];

struct Target {
    url: Url,
    paths: bool,
    headers: HeaderMap,
    forward: Vec<String>,
    methods: Vec<Method>,
    claim: Vec<HeaderName>,
    max_bytes: usize,
    session: Option<usize>,
    report: Vec<HeaderName>,
    replace: Vec<(StatusCode, HeaderValue, Bytes)>,
}

impl Target {
    fn parse(spec: RelaySpec) -> Result<Self, String> {
        let url = Url::parse(&spec.url).map_err(|_| "Invalid address".to_owned())?;
        if !matches!(url.scheme(), "http" | "https") || url.host().is_none() {
            return Err("The address must start with http:// or https://".into());
        }
        let mut headers = HeaderMap::new();
        for (name, value) in spec.headers {
            // Name the header and keep its value out of the message.
            let invalid = || format!("Invalid header {name}");
            let key = HeaderName::try_from(name.as_str()).map_err(|_| invalid())?;
            let mut value = HeaderValue::try_from(value).map_err(|_| invalid())?;
            value.set_sensitive(true);
            headers.insert(key, value);
        }
        let name = |name: String| {
            HeaderName::try_from(name.as_str()).map_err(|_| format!("Invalid header {name}"))
        };
        Ok(Self {
            url,
            paths: spec.paths,
            headers,
            forward: spec.forward,
            methods: spec
                .methods
                .iter()
                .map(|method| Method::from_bytes(method.as_bytes()))
                .collect::<Result<_, _>>()
                .map_err(|_| "Invalid method".to_owned())?,
            claim: spec.claim.into_iter().map(name).collect::<Result<_, _>>()?,
            max_bytes: spec.max_bytes,
            session: spec.session,
            report: spec
                .report
                .into_iter()
                .map(name)
                .collect::<Result<_, _>>()?,
            replace: spec
                .replace
                .into_iter()
                .map(|answer| {
                    let status = StatusCode::from_u16(answer.status).ok();
                    let kind = HeaderValue::try_from(answer.content_type).ok();
                    Some((status?, kind?, Bytes::from(answer.body)))
                })
                .collect::<Option<_>>()
                .ok_or("Invalid replacement")?,
        })
    }

    fn forwards(&self, name: &HeaderName) -> bool {
        let name = name.as_str();
        !NEVER.contains(&name)
            && self
                .forward
                .iter()
                .any(|rule| match rule.strip_suffix('*') {
                    Some(prefix) => name.starts_with(prefix),
                    None => name == rule,
                })
    }
}

struct Route {
    token: String,
    target: Arc<Target>,
    /// Values that the upstream issued through this route, by header.
    claimed: HashMap<HeaderName, VecDeque<HeaderValue>>,
    /// Dropping it ends the requests and streams that are still open.
    open: watch::Sender<()>,
}

struct Shared {
    routes: Mutex<HashMap<u64, Route>>,
    address: Mutex<Option<SocketAddr>>,
    /// Reading the system's certificates and proxy takes a moment, so wait
    /// for the first request and stay off the thread that draws.
    client: OnceCell<Result<Client, String>>,
    /// In the order of the answers. A forwarded request never waits for Lua.
    events: mpsc::UnboundedSender<(u64, NetEvent)>,
    /// Dropping it stops the listener.
    stop: Mutex<Option<oneshot::Sender<()>>>,
}

/// The relays of one workspace share a listener, which opens with the first.
#[derive(Clone)]
pub struct Relays(Arc<Shared>);

impl Relays {
    pub(super) fn new(reports: Reports) -> Self {
        let (events, mut received) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some((id, event)) = received.recv().await {
                if reports.send((id, Report::Event(event))).await.is_err() {
                    break;
                }
            }
        });
        Self(Arc::new(Shared {
            routes: Mutex::default(),
            address: Mutex::default(),
            client: OnceCell::new(),
            events,
            stop: Mutex::default(),
        }))
    }

    /// Close the relays of sessions that no longer exist and tell their owners.
    pub fn retain(&self, live: impl Fn(usize) -> bool) {
        let mut routes = self.0.routes.lock().unwrap();
        routes.retain(|id, route| {
            let keep = route.target.session.is_none_or(&live);
            if !keep {
                let _ = self.0.events.send((*id, NetEvent::Closed(None)));
            }
            keep
        });
    }

    fn address(&self) -> Result<SocketAddr, String> {
        let mut address = self.0.address.lock().unwrap();
        if let Some(address) = *address {
            return Ok(address);
        }
        // Only this machine can connect.
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| {
                listener.set_nonblocking(true)?;
                Ok(listener)
            })
            .map_err(|error| error.to_string())?;
        let local = listener.local_addr().map_err(|error| error.to_string())?;
        let (stop, stopped) = oneshot::channel();
        *self.0.stop.lock().unwrap() = Some(stop);
        tokio::spawn(listen(listener, Arc::downgrade(&self.0), stopped));
        *address = Some(local);
        Ok(local)
    }
}

impl Relay for Relays {
    fn open(&self, id: u64, spec: RelaySpec) -> Result<RelayEntry, String> {
        let target = Arc::new(Target::parse(spec)?);
        let address = self.address()?;
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|error| error.to_string())?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let route = Route {
            token: token.clone(),
            target,
            claimed: HashMap::new(),
            open: watch::channel(()).0,
        };
        self.0.routes.lock().unwrap().insert(id, route);
        Ok(RelayEntry {
            url: format!("http://{address}/{id}"),
            token,
        })
    }

    fn set(&self, id: u64, spec: RelaySpec) -> Result<(), String> {
        let target = Arc::new(Target::parse(spec)?);
        let mut routes = self.0.routes.lock().unwrap();
        let route = routes.get_mut(&id).ok_or("The relay is closed")?;
        route.target = target;
        Ok(())
    }

    fn close(&self, id: u64) {
        self.0.routes.lock().unwrap().remove(&id);
    }
}

async fn listen(
    listener: std::net::TcpListener,
    shared: Weak<Shared>,
    stopped: oneshot::Receiver<()>,
) {
    let Ok(listener) = TcpListener::from_std(listener) else {
        return;
    };
    let slots = Arc::new(Semaphore::new(CONNECTIONS));
    let mut stopped = std::pin::pin!(stopped);
    loop {
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        let stream = tokio::select! {
            next = listener.accept() => match next {
                Ok((stream, _)) => stream,
                Err(_) => continue,
            },
            _ = &mut stopped => return,
        };
        let shared = shared.clone();
        tokio::spawn(async move {
            let service = service_fn(move |request| {
                let shared = shared.upgrade();
                async move {
                    Ok::<_, Infallible>(match shared {
                        Some(shared) => exchange(&shared, request).await,
                        None => refuse(StatusCode::NOT_FOUND, "The relay is closed"),
                    })
                }
            });
            // A caller that hangs up drops the request it was waiting for,
            // which also cancels the upstream one.
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .serve_connection(TokioIo::new(stream), service)
                .await;
            drop(slot);
        });
    }
}

type Reply = Response<Either<Full<Bytes>, Piped>>;

fn refuse(status: StatusCode, message: &str) -> Reply {
    let body = serde_json::json!({ "error": message }).to_string();
    let mut response = Response::new(Either::Left(Full::new(Bytes::from(body))));
    *response.status_mut() = status;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Compare every byte, so the time taken says nothing about the credential.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

/// The bytes that a server reads after it resolves the escapes. A broken
/// escape stays as it came.
fn plain(text: &str) -> Vec<u8> {
    let hex = |byte: u8| (byte as char).to_digit(16).map(|digit| digit as u8);
    let mut bytes = text.bytes();
    let mut plain = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        let mut ahead = bytes.clone();
        let escaped = (byte == b'%')
            .then(|| Some(hex(ahead.next()?)? << 4 | hex(ahead.next()?)?))
            .flatten();
        plain.push(escaped.unwrap_or(byte));
        if escaped.is_some() {
            bytes = ahead;
        }
    }
    plain
}

/// The address for what a caller added after the one of its relay. `None`
/// when a server could read the path as one outside the configured address:
/// steps up or in place, separators hidden in escapes, backslashes, empty
/// names, control characters or escapes that mean nothing.
fn below(base: &Url, rest: &str, query: Option<&str>) -> Option<Url> {
    let mut url = base.clone();
    if !rest.is_empty() {
        let mut names = rest.strip_prefix('/')?.split('/').peekable();
        while let Some(name) = names.next() {
            // Only the last one can be empty, for an address that ends in a slash.
            if name.is_empty() && names.peek().is_some() {
                return None;
            }
            let read = plain(name);
            let escapes = name.matches('%').count();
            if name.len() - read.len() != 2 * escapes || std::str::from_utf8(&read).is_err() {
                return None;
            }
            let hidden = |byte: &u8| matches!(byte, b'/' | b'\\') || byte.is_ascii_control();
            // Some servers drop what follows a semicolon before they compare.
            let first = read.split(|byte| *byte == b';').next();
            if read.iter().any(hidden) || matches!(first, Some(b"." | b"..")) {
                return None;
            }
        }
        let root = base.path().trim_end_matches('/');
        let path = format!("{root}{rest}");
        url.set_path(&path);
        // The parser agrees that nothing was removed.
        let depth = |path: &str| path.matches('/').count();
        if !url.path().starts_with(&format!("{root}/")) || depth(url.path()) != depth(&path) {
            return None;
        }
    }
    if let Some(query) = query.filter(|query| !query.is_empty()) {
        // What the owner of the relay configured wins over what the caller sent.
        let own: Vec<Vec<u8>> = base
            .query_pairs()
            .map(|(name, _)| name.as_bytes().to_vec())
            .collect();
        let named = |pair: &&str| {
            let name = pair.split('=').next().unwrap_or_default();
            !own.contains(&plain(&name.replace('+', " ")))
        };
        let pairs = query.split('&').filter(named);
        let all: Vec<&str> = base.query().into_iter().chain(pairs).collect();
        url.set_query(Some(all.join("&").as_str()).filter(|query| !query.is_empty()));
    }
    Some(url)
}

async fn exchange(shared: &Shared, request: Request<Incoming>) -> Reply {
    // No browser page has a reason to call a relay.
    if request.headers().contains_key(header::ORIGIN) {
        return refuse(StatusCode::FORBIDDEN, "Browsers cannot use this relay");
    }
    // The relay comes first in the path. Only some of them forward the rest.
    let path = request.uri().path().strip_prefix('/').unwrap_or_default();
    let (id, rest) = match path.find('/') {
        Some(at) => path.split_at(at),
        None => (path, ""),
    };
    let rest = rest.to_owned();
    let id = Some(id)
        .filter(|id| id.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|id| id.parse::<u64>().ok());
    let bearer = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "));
    let (target, mut closed) = {
        let routes = shared.routes.lock().unwrap();
        let route = id.and_then(|id| routes.get(&id));
        // An unknown relay and a wrong credential look the same from outside.
        let known = |route: &&Route| {
            (route.target.paths || rest.is_empty())
                && bearer.is_some_and(|bearer| same(bearer, route.token.as_bytes()))
        };
        let Some(route) = route.filter(known) else {
            return refuse(
                StatusCode::UNAUTHORIZED,
                "This relay needs its own credential",
            );
        };
        for name in &route.target.claim {
            let issued = route.claimed.get(name);
            let owned = |value| issued.is_some_and(|values| values.contains(value));
            if !request.headers().get_all(name).iter().all(owned) {
                // Whoever holds a session of another relay starts its own.
                return refuse(StatusCode::NOT_FOUND, "Unknown session");
            }
        }
        (route.target.clone(), route.open.subscribe())
    };
    let id = id.unwrap();
    if !target.methods.contains(request.method()) {
        let mut response = refuse(StatusCode::METHOD_NOT_ALLOWED, "Method not allowed");
        let allow = target
            .methods
            .iter()
            .map(Method::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        if let Ok(allow) = HeaderValue::try_from(allow) {
            response.headers_mut().insert(header::ALLOW, allow);
        }
        return response;
    }
    let address = if target.paths {
        match below(&target.url, &rest, request.uri().query()) {
            Some(address) => address,
            None => return refuse(StatusCode::BAD_REQUEST, "This path is not allowed"),
        }
    } else {
        target.url.clone()
    };
    let (head, body) = request.into_parts();
    // Read no more than the limit, whatever the caller announced.
    let large = || refuse(StatusCode::PAYLOAD_TOO_LARGE, "The request is too large");
    if body.size_hint().lower() > target.max_bytes as u64 {
        return large();
    }
    let Ok(body) = Limited::new(body, target.max_bytes).collect().await else {
        return large();
    };
    let body = body.to_bytes();

    let mut headers = HeaderMap::new();
    for (name, value) in &head.headers {
        if target.forwards(name) || target.claim.contains(name) {
            headers.append(name, value.clone());
        }
    }
    // What the owner of the relay configured wins over what the caller sent.
    for (name, value) in &target.headers {
        headers.insert(name, value.clone());
    }
    let result = |status, error, headers| {
        let result = RelayResult {
            method: head.method.to_string(),
            path: target.paths.then(|| rest.clone()),
            status,
            error,
            headers,
        };
        let _ = shared.events.send((id, NetEvent::Relayed(result)));
    };
    let client = shared
        .client
        .get_or_init(|| async {
            match tokio::task::spawn_blocking(|| client(false)).await {
                Ok(client) => client.map_err(describe),
                Err(error) => Err(error.to_string()),
            }
        })
        .await;
    let sent = match client {
        Ok(client) => {
            let mut upstream = client
                .request(head.method.clone(), address)
                .headers(headers);
            if !body.is_empty() {
                upstream = upstream.body(body);
            }
            tokio::select! {
                sent = upstream.send() => sent.map_err(describe),
                _ = closed.changed() => return refuse(StatusCode::NOT_FOUND, "The relay is closed"),
            }
        }
        Err(error) => Err(error.clone()),
    };
    let upstream = match sent {
        Ok(upstream) => upstream,
        Err(error) => {
            result(None, Some(error), vec![]);
            return refuse(StatusCode::BAD_GATEWAY, "The server could not be reached");
        }
    };
    let status = upstream.status();
    // Even a successful tool result can quote its request headers. Keep a
    // literal bearer credential out of both legs of the response, including
    // headers that would otherwise become a future request's session ID.
    let bearer = target
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.as_bytes().strip_prefix(b"Bearer "))
        .filter(|value| !value.is_empty());
    if let Some(secret) = bearer
        && upstream
            .headers()
            .values()
            .any(|value| value.as_bytes().windows(secret.len()).any(|w| w == secret))
    {
        result(Some(status.as_u16()), None, vec![]);
        return refuse(
            StatusCode::BAD_GATEWAY,
            "The server returned a private credential",
        );
    }
    let reported = target.report.iter().filter_map(|name| {
        let values = upstream.headers().get_all(name).iter();
        let values: Vec<&str> = values.filter_map(|value| value.to_str().ok()).collect();
        (!values.is_empty()).then(|| (name.to_string(), values.join(", ")))
    });
    result(Some(status.as_u16()), None, reported.collect());
    // Following it would carry the headers to an address nobody configured.
    if status.is_redirection() {
        return refuse(
            StatusCode::BAD_GATEWAY,
            "The server answered with a redirect",
        );
    }
    if status.is_success() {
        let mut routes = shared.routes.lock().unwrap();
        let Some(route) = routes.get_mut(&id) else {
            return refuse(StatusCode::NOT_FOUND, "The relay is closed");
        };
        for name in &target.claim {
            let values = route.claimed.entry(name.clone()).or_default();
            for value in upstream.headers().get_all(name) {
                if !values.contains(value) {
                    values.push_back(value.clone());
                }
            }
            while values.len() > CLAIMS {
                values.pop_front();
            }
        }
    }
    // The owner of the relay words this answer. The upstream's body is dropped.
    if let Some((_, kind, body)) = target.replace.iter().find(|(code, ..)| *code == status) {
        let mut response = refuse(status, "");
        *response.body_mut() = Either::Left(Full::new(body.clone()));
        response
            .headers_mut()
            .insert(header::CONTENT_TYPE, kind.clone());
        return response;
    }
    let mut headers = HeaderMap::new();
    for (name, value) in upstream.headers() {
        if target.forwards(name) || target.claim.contains(name) {
            headers.append(name, value.clone());
        }
    }
    // An event stream has to arrive as it is sent.
    let cache = HeaderValue::from_static("no-store, no-transform");
    headers.insert(header::CACHE_CONTROL, cache);
    let mut response = Response::new(Either::Right(Piped {
        body: upstream.into(),
        secret: bearer.map(Bytes::copy_from_slice),
        pending: Bytes::new(),
        closed: Box::pin(async move {
            let _ = closed.changed().await;
        }),
    }));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    response
}

/// The body of the upstream, cut short when its relay closes.
struct Piped {
    body: reqwest::Body,
    secret: Option<Bytes>,
    pending: Bytes,
    closed: Pin<Box<dyn Future<Output = ()> + Send>>,
}

impl Body for Piped {
    type Data = Bytes;
    type Error = Box<dyn Error + Send + Sync>;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        if self.closed.as_mut().poll(cx).is_ready() {
            return Poll::Ready(Some(Err("The relay is closed".into())));
        }
        let Some(secret) = self.secret.clone() else {
            return Pin::new(&mut self.body).poll_frame(cx).map_err(Into::into);
        };
        loop {
            let frame = std::task::ready!(Pin::new(&mut self.body).poll_frame(cx));
            let mut data = match frame {
                None if self.pending.is_empty() => return Poll::Ready(None),
                None => {
                    return Poll::Ready(Some(Ok(Frame::data(std::mem::take(&mut self.pending)))));
                }
                Some(Err(error)) => return Poll::Ready(Some(Err(error.into()))),
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(data) => data,
                    Err(_) => continue, // Never forward unfiltered trailers.
                },
            };
            if !self.pending.is_empty() {
                data = Bytes::from([&self.pending[..], &data[..]].concat());
                self.pending = Bytes::new();
            }
            // Withhold only a possible prefix across chunks. In particular,
            // a complete SSE event must arrive without waiting for another.
            for (i, byte) in data.iter().enumerate() {
                if *byte != secret[0] {
                    continue;
                }
                if data[i..].starts_with(&secret) {
                    return Poll::Ready(Some(Err(
                        "The server returned a private credential".into()
                    )));
                }
                if secret.starts_with(&data[i..]) {
                    self.pending = data.split_off(i);
                    break;
                }
            }
            if !data.is_empty() {
                return Poll::Ready(Some(Ok(Frame::data(data))));
            }
        }
    }

    fn size_hint(&self) -> SizeHint {
        if self.secret.is_some() {
            SizeHint::default()
        } else {
            self.body.size_hint()
        }
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
