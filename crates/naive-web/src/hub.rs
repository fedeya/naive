//! Shared state between the plugin and the pages. Each page follows the latest
//! snapshot at its own pace, so a slow phone never holds back the workspace.
use std::{
    collections::{BTreeMap, HashMap},
    io,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{sleep, timeout},
};

use crate::{
    devices::Devices,
    protocol::{Action, DeviceInfo, Group, Input, Output, Session},
};

/// Keep a session watched while a page reloads or reconnects.
const LINGER: Duration = Duration::from_secs(5);
/// How long the first response waits for content before it shows a placeholder.
const FIRST: Duration = Duration::from_millis(1500);
const REPLY: Duration = Duration::from_secs(15);

struct Topic<T> {
    state: watch::Sender<Option<Arc<T>>>,
    viewers: usize,
}

struct Topics<T>(Mutex<HashMap<String, Topic<T>>>);

impl<T> Default for Topics<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T: PartialEq> Topics<T> {
    /// Returns whether this is the first viewer.
    fn open(&self, key: &str) -> (watch::Receiver<Option<Arc<T>>>, bool) {
        let mut topics = lock(&self.0);
        let topic = topics.entry(key.into()).or_insert_with(|| Topic {
            state: watch::channel(None).0,
            viewers: 0,
        });
        topic.viewers += 1;
        (topic.state.subscribe(), topic.viewers == 1)
    }

    /// Returns whether the last viewer left.
    fn close(&self, key: &str) -> bool {
        let mut topics = lock(&self.0);
        let Some(topic) = topics.get_mut(key) else {
            return false;
        };
        topic.viewers -= 1;
        let last = topic.viewers == 0;
        if last {
            topics.remove(key);
        }
        last
    }

    fn publish(&self, key: &str, value: T) {
        if let Some(topic) = lock(&self.0).get(key) {
            topic.state.send_if_modified(|state| {
                let changed = state.as_deref() != Some(&value);
                if changed {
                    *state = Some(Arc::new(value));
                }
                changed
            });
        }
    }

    fn keys(&self) -> Vec<String> {
        let mut keys: Vec<_> = lock(&self.0).keys().cloned().collect();
        keys.sort();
        keys
    }
}

/// A panic elsewhere must not take down every page.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

pub struct Hub {
    output: mpsc::UnboundedSender<Output>,
    lists: Topics<Vec<Group>>,
    sessions: Topics<Session>,
    replies: Mutex<HashMap<u64, oneshot::Sender<Option<String>>>>,
    requests: AtomicU64,
    devices: Mutex<Devices>,
    revoked: watch::Sender<()>,
    theme: watch::Sender<String>,
}

impl Hub {
    pub fn new(devices: Devices, output: mpsc::UnboundedSender<Output>) -> Arc<Self> {
        Arc::new(Self {
            output,
            lists: Topics::default(),
            sessions: Topics::default(),
            replies: Mutex::default(),
            requests: AtomicU64::new(1),
            devices: Mutex::new(devices),
            revoked: watch::channel(()).0,
            theme: watch::channel(String::new()).0,
        })
    }

    pub fn send(&self, output: Output) {
        // Without a workspace the process is about to exit.
        let _ = self.output.send(output);
    }

    pub fn devices(&self) -> MutexGuard<'_, Devices> {
        lock(&self.devices)
    }

    /// The colors as a stylesheet, empty until the plugin sends them.
    pub fn theme(&self) -> watch::Receiver<String> {
        self.theme.subscribe()
    }

    pub fn receive(&self, input: Input) -> io::Result<()> {
        match input {
            Input::Sessions { groups } => self.lists.publish("", groups),
            Input::Session(session) => {
                let id = session.id.clone();
                self.sessions.publish(&id, *session);
            }
            Input::Theme { light, colors } => {
                let css = theme(light, &colors)?;
                self.theme.send_if_modified(|current| {
                    let changed = *current != css;
                    *current = css;
                    changed
                });
            }
            Input::Result { request, error } => {
                if let Some(reply) = lock(&self.replies).remove(&request) {
                    let _ = reply.send(error);
                }
            }
            Input::Pair { base } => {
                let code = self.devices().offer(std::time::Instant::now())?;
                let url = format!("{}/pair?code={code}", base.trim_end_matches('/'));
                let qr = qr(&url)?;
                self.send(Output::Pairing { url, qr });
            }
            Input::Devices => {
                let devices = self.devices().list();
                self.send(Output::Devices { devices });
            }
            Input::Revoke { device } => {
                let saved = self.devices().revoke(&device);
                self.revoked.send_replace(());
                saved?;
                let devices = self.devices().list();
                self.send(Output::Devices { devices });
            }
        }
        Ok(())
    }

    /// Ask the plugin to act. Returns the reason if it refuses.
    pub async fn act(
        &self,
        device: &DeviceInfo,
        session: String,
        action: Action,
    ) -> Option<String> {
        let request = self.requests.fetch_add(1, Ordering::Relaxed);
        let (reply, result) = oneshot::channel();
        lock(&self.replies).insert(request, reply);
        self.send(Output::Action {
            request,
            device: device.name.clone(),
            session,
            action,
        });
        let result = timeout(REPLY, result).await;
        lock(&self.replies).remove(&request);
        match result {
            Ok(Ok(error)) => error,
            // It may still arrive, so do not suggest that nothing happened.
            _ => Some("Naive did not confirm. Check the session before you try again.".into()),
        }
    }

    pub fn list(self: &Arc<Self>, token: String) -> Viewer<Vec<Group>> {
        self.view(|hub| &hub.lists, "", token)
    }

    pub fn session(self: &Arc<Self>, id: &str, token: String) -> Viewer<Session> {
        self.view(|hub| &hub.sessions, id, token)
    }

    fn view<T: PartialEq + Send + Sync + 'static>(
        self: &Arc<Self>,
        topics: fn(&Hub) -> &Topics<T>,
        key: &str,
        token: String,
    ) -> Viewer<T> {
        let (state, first) = topics(self).open(key);
        if first {
            self.watch();
        }
        Viewer {
            hub: self.clone(),
            topics,
            key: key.into(),
            token,
            state,
            revoked: self.revoked.subscribe(),
        }
    }

    fn watch(&self) {
        // The list stays locked until the message is queued. Otherwise two pages
        // opening together could leave the older of both messages last.
        let lists = lock(&self.lists.0);
        self.send(Output::Watch {
            list: !lists.is_empty(),
            sessions: self.sessions.keys(),
        });
    }
}

/// One region of a page that shows a topic.
pub struct Viewer<T: PartialEq + Send + Sync + 'static> {
    hub: Arc<Hub>,
    topics: fn(&Hub) -> &Topics<T>,
    key: String,
    token: String,
    state: watch::Receiver<Option<Arc<T>>>,
    revoked: watch::Receiver<()>,
}

impl<T: PartialEq + Send + Sync + 'static> Viewer<T> {
    /// The latest value, giving the plugin a moment to provide the first one.
    pub async fn first(&mut self) -> Option<Arc<T>> {
        let _ = timeout(FIRST, self.state.wait_for(Option::is_some)).await;
        self.state.borrow_and_update().clone()
    }

    /// The next value, or None when this device lost its access.
    pub async fn next(&mut self) -> Option<Arc<T>> {
        loop {
            tokio::select! {
                changed = self.state.changed() => {
                    changed.ok()?;
                    if let Some(value) = self.state.borrow_and_update().clone() {
                        return Some(value);
                    }
                }
                _ = self.revoked.changed() => {
                    self.hub.devices().find(&self.token)?;
                }
            }
        }
    }
}

impl<T: PartialEq + Send + Sync + 'static> Drop for Viewer<T> {
    fn drop(&mut self) {
        let (hub, topics, key) = (self.hub.clone(), self.topics, std::mem::take(&mut self.key));
        let release = async move {
            sleep(LINGER).await;
            if topics(&hub).close(&key) {
                hub.watch();
            }
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(release);
        }
    }
}

/// Only names and colors can reach the page.
fn theme(light: bool, colors: &BTreeMap<String, String>) -> io::Result<String> {
    let mut css = format!(
        ":root{{color-scheme:{}",
        if light { "light" } else { "dark" }
    );
    for (name, color) in colors {
        let hex = color.strip_prefix('#').unwrap_or_default();
        if !name.bytes().all(|b| b.is_ascii_lowercase())
            || hex.len() != 6
            || !hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(io::Error::other(format!("Invalid color {name}")));
        }
        css += &format!(";--{name}:{color}");
    }
    Ok(css + "}")
}

/// Two modules per character, so the code stays square in a terminal.
fn qr(text: &str) -> io::Result<Vec<String>> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::L)
        .map_err(|error| io::Error::other(error.to_string()))?;
    let width = code.width();
    let colors = code.to_colors();
    // Scanners need the light margin.
    let dark = |x: usize, y: usize| {
        (2..width + 2).contains(&x)
            && (2..width + 2).contains(&y)
            && colors[(y - 2) * width + x - 2] == qrcode::Color::Dark
    };
    Ok((0..width + 4)
        .step_by(2)
        .map(|y| {
            (0..width + 4)
                .map(|x| match (dark(x, y), dark(x, y + 1)) {
                    (true, true) => '█',
                    (true, false) => '▀',
                    (false, true) => '▄',
                    (false, false) => ' ',
                })
                .collect()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_carries_only_colors() {
        let css = |name: &str, color: &str| theme(true, &[(name.into(), color.into())].into());
        assert_eq!(
            css("base", "#Ff00aa").unwrap(),
            ":root{color-scheme:light;--base:#Ff00aa}"
        );
        for (name, color) in [("base", "red"), ("base", "#fff;}"), ("a:b", "#ff00aa")] {
            assert!(css(name, color).is_err());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn pages_follow_the_latest_state_until_they_leave_or_lose_access() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut output) = mpsc::unbounded_channel();
        let hub = Hub::new(Devices::open(dir.path().join("d.json")).unwrap(), tx);
        let now = std::time::Instant::now();
        let code = hub.devices().offer(now).unwrap();
        let (token, device) = hub.devices().pair(&code, "Phone", now).unwrap().unwrap();

        let session = |title: &str| {
            Input::Session(Box::new(Session {
                id: "a".into(),
                title: title.into(),
                ..Default::default()
            }))
        };
        hub.receive(session("nobody is looking")).unwrap();
        let mut phone = hub.session("a", token.clone());
        let mut laptop = hub.session("a", token);
        assert!(
            matches!(output.recv().await, Some(Output::Watch { list: false, sessions }) if sessions == ["a"])
        );
        assert_eq!(phone.first().await, None);
        for title in ["one", "two", "two"] {
            hub.receive(session(title)).unwrap();
        }
        // A slow reader skips to the end.
        assert_eq!(phone.next().await.unwrap().title, "two");
        assert!(timeout(LINGER, phone.next()).await.is_err());

        drop(laptop.first().await);
        drop(laptop);
        sleep(LINGER * 2).await;
        assert!(output.try_recv().is_err());
        hub.receive(Input::Revoke { device: device.id }).unwrap();
        assert_eq!(phone.next().await, None);
        drop(phone);
        assert!(
            matches!(output.recv().await, Some(Output::Devices { devices }) if devices.is_empty())
        );
        assert!(
            matches!(output.recv().await, Some(Output::Watch { sessions, .. }) if sessions.is_empty())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_action_reports_the_answer_of_the_plugin_or_its_silence() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, mut output) = mpsc::unbounded_channel();
        let hub = Hub::new(Devices::open(dir.path().join("d.json")).unwrap(), tx);
        let device = DeviceInfo {
            id: "1".into(),
            name: "Phone".into(),
            paired: 0,
        };
        let plugin = async {
            for error in [None, Some("Busy".to_owned())] {
                let Some(Output::Action { request, .. }) = output.recv().await else {
                    panic!()
                };
                hub.receive(Input::Result { request, error }).unwrap();
            }
        };
        let page = async {
            for error in [None, Some("Busy".to_owned())] {
                assert_eq!(hub.act(&device, "a".into(), Action::Interrupt).await, error);
            }
        };
        tokio::join!(plugin, page);
        let silent = hub.act(&device, "a".into(), Action::Interrupt).await;
        assert!(silent.unwrap().contains("did not confirm"));
        assert!(lock(&hub.replies).is_empty());
    }
}
