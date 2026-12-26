//! HTTP for plugins. One client shares its connections between requests.
use std::{error::Error, future::Future, io, time::Duration};

use naive_client::{HttpHead, HttpResult, HttpSpec, NetEvent};
use reqwest::{Client, Method, Response, redirect::Policy};
use tokio::time::timeout;

use super::{Report, Reports};

const REDIRECTS: usize = 10;
/// A host that never answers should not use up a long deadline.
const CONNECT: Duration = Duration::from_secs(10);

/// Reading the system's certificates and proxy takes a moment, so wait for the
/// first request.
#[derive(Default)]
pub struct Clients {
    follow: Option<Client>,
    stay: Option<Client>,
}

impl Clients {
    pub fn get(&mut self, redirect: bool) -> Result<Client, String> {
        let slot = if redirect {
            &mut self.follow
        } else {
            &mut self.stay
        };
        if slot.is_none() {
            *slot = Some(client(redirect).map_err(describe)?);
        }
        Ok(slot.clone().unwrap())
    }
}

/// Relays use it too, so both reach the network in the same way.
pub(super) fn client(redirect: bool) -> reqwest::Result<Client> {
    let policy = Policy::custom(|attempt| {
        let from = attempt.previous().last().map(|url| url.scheme());
        if from == Some("https") && attempt.url().scheme() != "https" {
            attempt.error(io::Error::other("Refused a redirect from HTTPS to HTTP"))
        } else if attempt.previous().len() > REDIRECTS {
            attempt.error(io::Error::other("Too many redirects"))
        } else {
            attempt.follow()
        }
    });
    Client::builder()
        .user_agent(concat!("naive/", env!("CARGO_PKG_VERSION")))
        // The address of a request can hold a secret.
        .referer(false)
        .connect_timeout(CONNECT)
        .redirect(if redirect { policy } else { Policy::none() })
        .build()
}

/// Every cause, without the address, since a notice could show its secrets.
pub(super) fn describe(error: reqwest::Error) -> String {
    let error = error.without_url();
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        let more = error.to_string();
        if !text.contains(&more) {
            text = format!("{text} · {more}");
        }
        cause = error.source();
    }
    text
}

/// Report the response, or whatever arrived before it failed.
pub async fn run(
    id: u64,
    client: Result<Client, String>,
    spec: HttpSpec,
    reports: &Reports,
) -> HttpResult {
    let mut result = HttpResult::default();
    if let Err(error) = exchange(id, client, spec, reports, &mut result).await {
        // Half a body looks like a whole one.
        result.body.clear();
        result.error = Some(error);
    }
    result
}

async fn exchange(
    id: u64,
    client: Result<Client, String>,
    spec: HttpSpec,
    reports: &Reports,
    result: &mut HttpResult,
) -> Result<(), String> {
    let method =
        Method::from_bytes(spec.method.as_bytes()).map_err(|_| "Invalid method".to_owned())?;
    let mut request = client?.request(method, &spec.url);
    for (name, value) in spec.headers {
        request = request.header(name, value);
    }
    if let Some(body) = spec.body {
        request = request.body(body);
    }
    let send = async { request.send().await.map_err(describe) };
    if spec.stream {
        // Events can keep coming for hours. Only the start has a deadline.
        let mut response = limit(spec.timeout, send).await?;
        let head = head(&response);
        result.head = Some(head.clone());
        let _ = reports
            .send((id, Report::Event(NetEvent::Head(head))))
            .await;
        while let Some(chunk) = response.chunk().await.map_err(describe)? {
            let data = NetEvent::Data(chunk.to_vec());
            let _ = reports.send((id, Report::Event(data))).await;
        }
        return Ok(());
    }
    limit(spec.timeout, async {
        let mut response = send.await?;
        result.head = Some(head(&response));
        let large = || format!("The response is larger than {} bytes", spec.max_bytes);
        let size = response.content_length().unwrap_or(0);
        // A reply to HEAD announces a body that never comes.
        if size > spec.max_bytes as u64 && spec.method != "HEAD" {
            return Err(large());
        }
        while let Some(chunk) = response.chunk().await.map_err(describe)? {
            if result.body.len() + chunk.len() > spec.max_bytes {
                return Err(large());
            }
            result.body.extend_from_slice(&chunk);
        }
        Ok(())
    })
    .await
}

/// How a request and a relay give up on a server that does not answer.
pub(super) async fn limit<T>(
    limit: Duration,
    work: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    timeout(limit, work)
        .await
        .unwrap_or_else(|_| Err("The request timed out".into()))
}

fn head(response: &Response) -> HttpHead {
    let headers = response.headers();
    HttpHead {
        status: response.status().as_u16(),
        url: response.url().to_string(),
        headers: headers
            .keys()
            .map(|name| {
                let values: Vec<_> = headers.get_all(name).iter().map(|v| v.as_bytes()).collect();
                (name.to_string(), values.join(&b", "[..]))
            })
            .collect(),
    }
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
