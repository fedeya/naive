//! The pages. Each region that can change re-renders on its own, so a long
//! conversation only sends the turn that is still being written.
use std::{sync::Arc, time::Instant};

use serde::Deserialize;
use topcoat::{
    Result,
    asset::{AssetBundle, RouterBuilderAssetExt},
    context::{Cx, context},
    cookie::{Cookie, CookieLayer, Cookies, SameSite, cookies, time::Duration},
    router::{
        Body, Next, Router, Slot,
        content::Form,
        error::{SeeOther, redirect, see_other},
        layer, layout, page, path_param, query_params,
        request::headers,
        response::Response,
        route,
    },
    runtime::{Event, RuntimeLayer, connected, link, procedure, signal},
    view::{Unescaped, View, component, emit, live, view},
};

use crate::{
    hub::{Hub, Viewer},
    markdown,
    protocol::{Action, Answer, Block, DeviceInfo, Mark, Output, Request, Session, Turn},
};

const COOKIE: &str = "naive_device";

/// The pixel letters of the mockup.
const LOGO: &str = "M0 2h5v1h-5zM0 3h2v4h-2zM4 3h2v4h-2zM8 2h4v1h-4zM11 3h2v4h-2zM8 4h3v1h-3zM7 5h2v1h-2zM8 6h3v1h-3zM14 0h2v1h-2zM14 2h2v5h-2zM17 2h2v3h-2zM21 2h2v3h-2zM18 5h4v1h-4zM19 6h2v1h-2zM25 2h4v1h-4zM24 3h2v3h-2zM28 3h2v1h-2zM26 4h4v1h-4zM25 6h5v1h-5z";

pub fn router(hub: Arc<Hub>, assets: AssetBundle) -> Router {
    Router::builder()
        .with(hub)
        .assets(assets)
        .layout(document)
        .page(home)
        .page(conversation)
        .page(pairing)
        .route(pair)
        .route(answer)
        .route(style)
        .route(script)
        .route(icon)
        .route(submit)
        .route(press)
        .route(interrupt)
        .layer(CookieLayer::new())
        .layer(protect)
        .layer(RuntimeLayer::new())
        .build()
}

fn hub(cx: &Cx) -> &Arc<Hub> {
    context::<Arc<Hub>>(cx)
}

/// Every handler that shows or changes something starts here. Regions,
/// procedures and forms each have their own endpoint.
fn device(cx: &Cx) -> Result<(String, DeviceInfo)> {
    let token = cookies(cx)
        .get(COOKIE)
        .map(|cookie| cookie.value().to_owned());
    let device = token.and_then(|token| {
        let device = hub(cx).devices().find(&token)?;
        Some((token, device))
    });
    device.ok_or_else(|| redirect("/pair").into())
}

#[layer("/")]
async fn protect(cx: &Cx, body: Body, next: Next<'_>) -> Result<Response> {
    let mut response = next.run(cx, body).await?;
    let headers = response.headers_mut();
    for (name, value) in [
        // Agent text cannot load anything, submit elsewhere or be framed.
        (
            "content-security-policy",
            "default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; \
             style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; \
             object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        ),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
    ] {
        headers.insert(name, value.parse()?);
    }
    if !headers.contains_key("cache-control") {
        headers.insert("cache-control", "no-store".parse()?);
    }
    Ok(response)
}

#[route(GET "/style.css")]
async fn style(cx: &Cx) -> Result<Response> {
    asset("text/css; charset=utf-8", include_str!("style.css"))
}

#[route(GET "/app.js")]
async fn script(cx: &Cx) -> Result<Response> {
    asset("text/javascript; charset=utf-8", include_str!("app.js"))
}

#[route(GET "/icon.svg")]
async fn icon(cx: &Cx) -> Result<Response> {
    asset("image/svg+xml", include_str!("icon.svg"))
}

fn asset(kind: &str, text: &'static str) -> Result<Response> {
    Ok(Response::builder()
        .header("content-type", kind)
        .header("cache-control", "no-cache")
        .body(Body::from(text))?)
}

#[layout("/")]
async fn document(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    let theme = hub(cx).theme().borrow().clone();
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content">
                <meta name="apple-mobile-web-app-capable" content="yes">
                <meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
                <title>"Naive"</title>
                <link rel="icon" href="/icon.svg">
                <link rel="stylesheet" href="/style.css">
                <style>(theme)</style>
                topcoat::runtime::script()
                <script src="/app.js" defer=""></script>
            </head>
            <body>(slot)</body>
        </html>
    })
}

#[component]
async fn logo(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <svg class="logo" role="img" aria-label="Naive" viewBox="0 0 30 7" fill="currentColor" shape-rendering="crispEdges">
            <path d=(LOGO)></path>
        </svg>
    })
}

#[component]
async fn mark_view(cx: &Cx, mark: Mark) -> Result<impl View> {
    Ok(view! {
        <span class=(format!("mark {}{}", mark.tone, if mark.busy { " busy" } else { "" })) aria-hidden="true">
            if !mark.busy { (&mark.text) }
        </span>
    })
}

/// Follow `:colorscheme` while a page is open.
#[component]
async fn colors(cx: &Cx) -> Result<impl View> {
    Ok(live! {
        let mut theme = hub(cx).theme();
        loop {
            let css = theme.borrow_and_update().clone();
            let token = emit! { <style>(css)</style> }?;
            if !connected(cx) || theme.changed().await.is_err() {
                break Ok(token);
            }
        }
    })
}

#[page("/")]
async fn home(cx: &Cx) -> Result<impl View> {
    device(cx)?;
    Ok(view! {
        <div class="app at-list">
            colors()
            sidebar(current: "")
            <main class="empty">logo()<p>"Choose a session"</p></main>
        </div>
    })
}

path_param!(session_id);

#[page("/s/{session_id}")]
async fn conversation(cx: &Cx) -> Result<impl View> {
    device(cx)?;
    let id = session_id(cx).to_owned();
    Ok(view! {
        <div class="app at-session">
            colors()
            sidebar(current: &id)
            <main>
                heading(id: &id)
                turns(id: &id)
                <div class="dock">
                    requests(id: &id)
                    composer(id: &id)
                </div>
            </main>
        </div>
    })
}

#[component]
async fn sidebar(cx: &Cx, current: &str) -> Result<impl View> {
    let current = current.to_owned();
    Ok(live! {
        let (token, _) = device(cx)?;
        let mut list = hub(cx).list(token);
        let mut groups = list.first().await;
        loop {
            let token = emit! {
                <nav class="sessions">
                    <h1>logo()</h1>
                    if let Some(groups) = &groups {
                        if groups.is_empty() {
                            <p class="muted">"No sessions yet"</p>
                        }
                        #[key(group.title.clone())]
                        for group in groups.iter() {
                            <section>
                                <h2>(&group.title) <span>(group.sessions.len().to_string())</span></h2>
                                #[key(entry.id.clone())]
                                for entry in &group.sessions {
                                    <div
                                        id=(format!("entry-{}", entry.id))
                                        class=(format!("entry{}{}",
                                            if entry.id == current { " current" } else { "" },
                                            if entry.unread { " unread" } else { "" }))
                                    >
                                        link(
                                            href: format!("/s/{}", entry.id),
                                            mark_view(mark: entry.mark.clone())
                                            <span class="title">(&entry.title)</span>
                                            <time>(&entry.time)</time>
                                            <span class="detail">(&entry.detail)</span>
                                            if let Some(note) = &entry.note {
                                                <span class="note">(note)</span>
                                            }
                                        )
                                    </div>
                                }
                            </section>
                        }
                    } else {
                        <p class="muted">"Waiting for Naive…"</p>
                    }
                </nav>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            groups = Some(list.next().await.ok_or_else(|| redirect("/pair"))?);
        }
    })
}

/// The part of a session that one region shows. Other changes do not redraw it.
struct Part<T, F> {
    viewer: Viewer<Session>,
    select: F,
    value: Option<T>,
}

impl<T: PartialEq, F: Fn(&Session) -> T> Part<T, F> {
    async fn open(cx: &Cx, id: &str, select: F) -> Result<Self> {
        let (token, _) = device(cx)?;
        let mut viewer = hub(cx).session(id, token);
        let value = viewer.first().await.as_deref().map(&select);
        Ok(Self {
            viewer,
            select,
            value,
        })
    }

    async fn next(&mut self) -> Result<()> {
        loop {
            let session = self.viewer.next().await.ok_or_else(|| redirect("/pair"))?;
            let value = Some((self.select)(&session));
            if value != self.value {
                self.value = value;
                return Ok(());
            }
        }
    }
}

#[component]
async fn heading(cx: &Cx, id: &str) -> Result<impl View> {
    let id = id.to_owned();
    Ok(live! {
        let mut part = Part::open(cx, &id, |s| {
            (s.title.clone(), s.detail.clone(), s.status.clone(), s.mark.clone())
        }).await?;
        loop {
            let (title, detail, status, mark) = part.value.clone().unwrap_or_default();
            let tone = mark.tone.clone();
            let token = emit! {
                <header>
                    link(
                        href: "/",
                        <svg class="back" role="img" aria-label="Sessions" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.75">
                            <path d="M10 3 5 8l5 5"></path>
                        </svg>
                    )
                    mark_view(mark: mark)
                    <strong>(title)</strong>
                    <span class="detail">
                        if !status.is_empty() {
                            <span class=(tone)>(status)</span>
                            " · "
                        }
                        (detail)
                    </span>
                </header>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            part.next().await?;
        }
    })
}

#[component]
async fn turns(cx: &Cx, id: &str) -> Result<impl View> {
    let id = id.to_owned();
    Ok(live! {
        let mut part = Part::open(cx, &id, |s| {
            (s.notice.clone(), s.turns.iter().map(|t| t.id).collect::<Vec<_>>())
        }).await?;
        loop {
            let loading = part.value.is_none();
            let (notice, turns) = part.value.clone().unwrap_or_default();
            let content = async {
                emit! {
                    <div class="turns">
                        if loading {
                            <p class="muted">"Waiting for Naive…"</p>
                        }
                        if let Some(notice) = &notice {
                            <p class="muted">(notice)</p>
                        }
                        #[key(turn)]
                        for turn in turns {
                            turn_view(id: &id, turn: turn)
                        }
                    </div>
                }
            };
            if !connected(cx) {
                break content.await;
            }
            // Emitting lasts as long as the turns inside are live, so a new
            // list of turns has to interrupt it.
            tokio::select! {
                biased;
                done = async { content.await?; std::future::pending::<Result<()>>().await } => done?,
                changed = part.next() => changed?,
            }
        }
    })
}

#[component]
async fn turn_view(cx: &Cx, id: &str, turn: usize) -> Result<impl View> {
    let id = id.to_owned();
    Ok(live! {
        let mut part = Part::open(cx, &id, move |s| {
            s.turns.iter().find(|t| t.id == turn).cloned()
        }).await?;
        loop {
            let current: Arc<Turn> = part.value.clone().flatten().unwrap_or_default();
            let token = emit! {
                <article id=(format!("turn-{turn}"))>
                    if !current.prompt.is_empty() {
                        <div class="prompt">(&current.prompt)</div>
                    }
                    for block in &current.blocks {
                        match block {
                            Block::Message { id, text } => {
                                <div id=(format!("item-{turn}-{id}")) class="message">
                                    (Unescaped::new_unchecked(markdown::render(text)))
                                </div>
                            }
                            Block::Fold { id, count, tone, busy, lines } => {
                                <details id=(format!("item-{turn}-{id}")) class=(if *busy { "busy" } else { "" })>
                                    <summary>
                                        if let Some(line) = lines.last() {
                                            <b>(&line.name)</b>
                                            <span>(&line.text)</span>
                                        }
                                        <em class=(tone)>(count)</em>
                                    </summary>
                                    <ul>
                                        for line in lines {
                                            <li class=(&line.tone)><b>(&line.name)</b> <span>(&line.text)</span></li>
                                        }
                                    </ul>
                                </details>
                            }
                        }
                    }
                    if let Some(note) = &current.note {
                        <p class=(format!("state {}{}", current.tone, if current.busy { " busy" } else { "" }))>(note)</p>
                    }
                </article>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            part.next().await?;
        }
    })
}

#[component]
async fn requests(cx: &Cx, id: &str) -> Result<impl View> {
    let id = id.to_owned();
    Ok(live! {
        let mut part = Part::open(cx, &id, |s| s.requests.clone()).await?;
        loop {
            let requests = part.value.clone().unwrap_or_default();
            let token = emit! {
                <div class="requests">
                    #[key(request.id.clone())]
                    for request in requests {
                        request_view(session: &id, request: request)
                    }
                </div>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            part.next().await?;
        }
    })
}

#[component]
async fn request_view(cx: &Cx, session: &str, request: Request) -> Result<impl View> {
    let error = signal(cx, String::new);
    let session = session.to_owned();
    let item = request.id.clone();
    let action = format!("/s/{session}/answer");
    Ok(view! {
        <section id=(format!("request-{}", request.id)) class="request">
            <h2>(&request.title)</h2>
            if !request.body.is_empty() {
                <pre>(&request.body)</pre>
            }
            if request.busy {
                <p class="muted">"Answering…"</p>
            } else if request.questions.is_empty() {
                <div class="buttons">
                    for button in &request.buttons {
                        let id = button.id.clone();
                        <button
                            class=(&button.id)
                            title=(&button.detail)
                            @click=$(async |_e| {
                                error.set(press(session, item, id).await);
                            })
                        >
                            (&button.label)
                        </button>
                    }
                </div>
            } else {
                <form method="post" action=(action)>
                    <input type="hidden" name="item" value=(&request.id)>
                    <input type="hidden" name="count" value=(request.questions.len().to_string())>
                    for (index, question) in request.questions.iter().enumerate() {
                        <fieldset>
                            <legend>(&question.title)</legend>
                            for (option, choice) in question.options.iter().enumerate() {
                                <label>
                                    <input type="radio" name=(format!("choice{index}")) value=((option + 1).to_string())>
                                    <span>
                                        (&choice.label)
                                        <small>(&choice.detail)</small>
                                    </span>
                                </label>
                            }
                            if question.write {
                                <input type="text" name=(format!("text{index}")) placeholder="Write your own answer" autocomplete="off">
                            }
                        </fieldset>
                    }
                    <p class="error"></p>
                    <div class="buttons"><button class="approve">"Answer"</button></div>
                </form>
            }
            <p class="error" :hidden=$(error.get().is_empty())>$(error.get())</p>
        </section>
    })
}

#[component]
async fn composer(cx: &Cx, id: &str) -> Result<impl View> {
    let draft = signal(cx, String::new);
    let error = signal(cx, String::new);
    let sending = signal(cx, || false);
    let session = id.to_owned();
    Ok(view! {
        <div class="composer">
            <p class="error" :hidden=$(error.get().is_empty())>$(error.get())</p>
            <textarea
                rows="1"
                aria-label="Message"
                placeholder="Write a message…"
                :value=$(draft.get())
                @input=$(|e: Event| draft.set(e.target.value))
            ></textarea>
            <div class="tools">
                tools(id: id)
                <button
                    class="send"
                    :disabled=$(if sending.get() { true } else { draft.get().trim().is_empty() })
                    @click=$(async |_e| {
                        sending.set(true);
                        let reason = submit(session, draft.get()).await;
                        if reason.is_empty() {
                            draft.set("".to_owned());
                        }
                        error.set(reason);
                        sending.set(false);
                    })
                >"Send"<kbd>"↵"</kbd></button>
            </div>
        </div>
    })
}

/// Who answers, or why nobody can now, and the way to stop it.
#[component]
async fn tools(cx: &Cx, id: &str) -> Result<impl View> {
    let id = id.to_owned();
    Ok(live! {
        let mut part = Part::open(cx, &id, |s| {
            (s.agent.clone(), s.blocked.clone(), s.interruptible)
        }).await?;
        loop {
            let session = id.clone();
            let (agent, blocked, interruptible) = part.value.clone().unwrap_or_default();
            let token = emit! {
                if let Some(reason) = &blocked {
                    <span class="about">(reason)</span>
                } else {
                    <span class="about agent">(agent)</span>
                }
                if interruptible {
                    <button class="stop" @click=$(async |_e| {
                        interrupt(session).await;
                    })>"Stop"</button>
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            part.next().await?;
        }
    })
}

async fn act(cx: &Cx, session: String, action: Action) -> Result<String> {
    let (_, device) = device(cx)?;
    Ok(hub(cx)
        .act(&device, session, action)
        .await
        .unwrap_or_default())
}

// Each returns why it failed, or nothing.
#[procedure("/act/send")]
async fn submit(cx: &Cx, session: String, text: String) -> Result<String> {
    act(cx, session, Action::Send { text }).await
}

#[procedure("/act/press")]
async fn press(cx: &Cx, session: String, item: String, button: String) -> Result<String> {
    act(cx, session, Action::Press { item, button }).await
}

#[procedure("/act/interrupt")]
async fn interrupt(cx: &Cx, session: String) -> Result<String> {
    act(cx, session, Action::Interrupt).await
}

/// Sent by `app.js`, which shows the reason next to the form.
#[route(POST "/s/{session_id}/answer")]
async fn answer(cx: &Cx, Form(fields): Form<Vec<(String, String)>>) -> Result<String> {
    let field = |name: &str| {
        let found = fields.iter().find(|(key, _)| key == name);
        found.map(|(_, value)| value.as_str()).unwrap_or_default()
    };
    // The plugin checks the answers against the request.
    let count = field("count").parse().unwrap_or(0).min(32);
    let answers = (0..count)
        .map(|index: usize| Answer {
            choice: field(&format!("choice{index}")).parse().ok(),
            text: field(&format!("text{index}")).trim().to_owned(),
        })
        .collect();
    let session = session_id(cx).to_owned();
    let item = field("item").to_owned();
    act(cx, session, Action::Answer { item, answers }).await
}

#[query_params(error = bad_request)]
struct PairQuery {
    code: Option<String>,
}

/// Opening the link changes nothing, because previews open links too.
#[page("/pair")]
async fn pairing(cx: &Cx) -> Result<impl View> {
    let code = query_params::<PairQuery>(cx)?
        .code
        .clone()
        .unwrap_or_default();
    let valid = hub(cx).devices().offered(&code, Instant::now());
    Ok(view! {
        <main class="pair">
            <h1>logo()</h1>
            if valid {
                <form method="post" action="/pair">
                    <input type="hidden" name="code" value=(code)>
                    <label>
                        "Name this device"
                        <input type="text" name="name" placeholder="Phone" maxlength="60" autocomplete="off">
                    </label>
                    <button class="approve">"Pair"</button>
                </form>
                <p class="muted">"It will be able to read your sessions, send messages and approve what agents ask."</p>
            } else {
                <p>"This device is not paired, or the link expired."</p>
                <p class="muted">"Run :web in Naive, choose Pair a device and open the new link."</p>
            }
        </main>
    })
}

#[derive(Deserialize)]
struct PairForm {
    code: String,
    name: String,
}

#[route(POST "/pair")]
async fn pair(cx: &Cx, Form(form): Form<PairForm>) -> Result<SeeOther> {
    let paired = hub(cx)
        .devices()
        .pair(&form.code, &form.name, Instant::now())?;
    let Some((token, device)) = paired else {
        return Ok(see_other("/pair"));
    };
    let https = headers(cx)
        .get("x-forwarded-proto")
        .is_some_and(|proto| proto == "https");
    cookies(cx).add(
        Cookie::build((COOKIE, token))
            .path("/")
            .max_age(Duration::days(400))
            .http_only(true)
            .secure(https)
            .same_site(SameSite::Lax),
    );
    hub(cx).send(Output::Paired { device });
    Ok(see_other("/"))
}
