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
    protocol::{Action, Answer, Block, DeviceInfo, Output, Request, Session, Turn},
};

const COOKIE: &str = "naive_device";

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

fn asset(kind: &str, text: &'static str) -> Result<Response> {
    Ok(Response::builder()
        .header("content-type", kind)
        .header("cache-control", "no-cache")
        .body(Body::from(text))?)
}

#[layout("/")]
async fn document(cx: &Cx, slot: Slot<'_>) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover, interactive-widget=resizes-content">
                <meta name="color-scheme" content="dark light">
                <title>"Naive"</title>
                <link rel="stylesheet" href="/style.css">
                topcoat::runtime::script()
                <script src="/app.js" defer=""></script>
            </head>
            <body>(slot)</body>
        </html>
    })
}

#[page("/")]
async fn home(cx: &Cx) -> Result<impl View> {
    device(cx)?;
    Ok(view! {
        <div class="app at-list">
            sidebar(current: "")
            <main class="empty"><p>"Choose a session"</p></main>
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
            sidebar(current: &id)
            <main>
                heading(id: &id)
                turns(id: &id)
                requests(id: &id)
                composer(id: &id)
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
                    <h1>"Naive"</h1>
                    if let Some(groups) = &groups {
                        if groups.is_empty() {
                            <p class="muted">"No sessions yet"</p>
                        }
                        #[key(group.title.clone())]
                        for group in groups.iter() {
                            <section>
                                <h2>(&group.title)</h2>
                                #[key(entry.id.clone())]
                                for entry in &group.sessions {
                                    <div
                                        id=(format!("entry-{}", entry.id))
                                        class=(format!("entry {}{}{}", entry.tone,
                                            if entry.id == current { " current" } else { "" },
                                            if entry.unread { " unread" } else { "" }))
                                    >
                                        link(
                                            href: format!("/s/{}", entry.id),
                                            <span class="title">(&entry.title)</span>
                                            <span class="label">(&entry.label)</span>
                                            <span class="detail">(&entry.detail)</span>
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
            [&s.title, &s.detail, &s.tone, &s.label].map(String::clone)
        }).await?;
        loop {
            let [title, detail, tone, label] = part.value.clone().unwrap_or_default();
            let token = emit! {
                <header>
                    link(href: "/", <span class="back" aria-label="Sessions">"‹"</span>)
                    <div>
                        <strong>(title)</strong>
                        <span class="detail">(detail)</span>
                    </div>
                    <span class=(format!("label {tone}"))>(label)</span>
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
                            Block::Fold { id, title, lines } => {
                                <details id=(format!("item-{turn}-{id}"))>
                                    <summary>(title)</summary>
                                    <ul>
                                        for line in lines {
                                            <li class=(&line.tone)>(&line.text)</li>
                                        }
                                    </ul>
                                </details>
                            }
                        }
                    }
                    if let Some(note) = &current.note {
                        <p class="note">(note)</p>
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
            <div class="row">
                <textarea
                    rows="1"
                    aria-label="Message"
                    placeholder="Message"
                    :value=$(draft.get())
                    @input=$(|e: Event| draft.set(e.target.value))
                ></textarea>
                stop(id: id)
                <button
                    class="send"
                    aria-label="Send"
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
                >"↑"</button>
            </div>
        </div>
    })
}

#[component]
async fn stop(cx: &Cx, id: &str) -> Result<impl View> {
    let id = id.to_owned();
    Ok(live! {
        let mut part = Part::open(cx, &id, |s| s.interruptible).await?;
        loop {
            let session = id.clone();
            let token = emit! {
                if part.value == Some(true) {
                    <button class="stop" aria-label="Stop" @click=$(async |_e| {
                        interrupt(session).await;
                    })>"■"</button>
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
            <h1>"Naive"</h1>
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
