use super::{App, Capabilities, Catalog, Effect, OptionChoice, OptionSpec, SessionId, Settings};

impl App {
    pub fn remote_default(&mut self, host: &str, backend: Option<String>) {
        self.projection
            .remote
            .entry(host.into())
            .or_default()
            .default_backend = backend;
    }
    pub(super) fn default_for(&self, host: Option<&str>) -> &str {
        self.catalog(host)
            .default_backend
            .as_deref()
            .unwrap_or(&self.default_backend)
    }
    pub fn remote_provider(
        &mut self,
        host: &str,
        name: String,
        caps: Capabilities,
        options: Vec<OptionSpec>,
        offline: Option<String>,
    ) {
        let catalog = self.projection.remote.entry(host.to_owned()).or_default();
        catalog.capabilities.insert(name.clone(), caps);
        catalog.offline.remove(&name);
        if let Some(reason) = offline {
            catalog.offline.insert(name.clone(), reason);
        }
        catalog.options.insert(name, options);
    }
    pub fn remove_providers(&mut self, host: &str) {
        self.projection.remote.remove(host);
    }
    pub(super) fn catalog(&self, host: Option<&str>) -> &Catalog {
        static EMPTY: std::sync::LazyLock<Catalog> = std::sync::LazyLock::new(Catalog::default);
        match host {
            None => &self.projection.local,
            Some(host) => self.projection.remote.get(host).unwrap_or(&EMPTY),
        }
    }
    pub(super) fn catalog_for(&self, id: SessionId) -> &Catalog {
        self.catalog(self.sessions()[id.index()].host.as_deref())
    }
    pub fn providers(&self) -> impl Iterator<Item = (&str, Capabilities, &[OptionSpec])> {
        self.projection
            .local
            .capabilities
            .iter()
            .map(|(name, &caps)| {
                (
                    name.as_str(),
                    caps,
                    self.projection
                        .local
                        .options
                        .get(name)
                        .map_or(&[][..], Vec::as_slice),
                )
            })
    }
    pub fn capabilities(&self, id: SessionId) -> Option<&Capabilities> {
        self.catalog_for(id).capabilities.get(self.backend(id))
    }
    /// The option values that the next prompt will use. Empty until the backend
    /// has connected.
    pub fn options(&self, id: SessionId) -> Vec<(&OptionSpec, &OptionChoice)> {
        self.preview_options(self.backend(id), Some(id), &Settings::new())
    }

    /// Resolve a proposed selection without switching agents or mutating a session.
    pub fn preview_options(
        &self,
        backend: &str,
        id: Option<SessionId>,
        overrides: &Settings,
    ) -> Vec<(&OptionSpec, &OptionChoice)> {
        self.preview_in(
            id.map_or(&self.projection.local, |id| self.catalog_for(id)),
            backend,
            id,
            overrides,
        )
    }
    /// Preview a fresh session on a mounted host.
    pub fn preview_options_on(
        &self,
        host: &str,
        backend: &str,
        overrides: &Settings,
    ) -> Vec<(&OptionSpec, &OptionChoice)> {
        self.preview_in(self.catalog(Some(host)), backend, None, overrides)
    }
    pub(super) fn preview_in<'a>(
        &'a self,
        catalog: &'a Catalog,
        backend: &str,
        id: Option<SessionId>,
        overrides: &Settings,
    ) -> Vec<(&'a OptionSpec, &'a OptionChoice)> {
        let Some(specs) = catalog.options.get(backend) else {
            return Vec::new();
        };
        let mut layers = vec![overrides];
        if let Some(session) = id.and_then(|id| self.projection.workspace.get(id)) {
            if session.provider_or(self.default_for(session.host.as_deref())) == backend {
                layers.push(&session.meta.options);
            } else {
                layers.extend(session.provider_options.get(backend));
            }
        }
        layers.extend(self.option_defaults.get(backend).map(|d| &d.values));
        naive_core::resolve(specs, &layers)
    }

    pub fn change_backend(
        &mut self,
        session: SessionId,
        backend: String,
        remember: bool,
        options: Settings,
    ) -> Option<Effect> {
        let switching = self.backend(session) != backend;
        if !switching && options.is_empty() {
            return Some(Effect::None);
        }
        if !self.claim(session) {
            return None;
        }
        let source = (remember || !switching).then_some(session);
        if !self.valid_options(self.catalog_for(session), &backend, source, &options) {
            self.view.notice = Some("These options are no longer available".into());
            return None;
        }
        if switching
            && !self
                .projection
                .workspace
                .set_backend(session, backend, remember)
        {
            self.view.notice =
                Some("Wait for the current turn to finish before switching agents".into());
            return None;
        }
        for (key, value) in options {
            self.projection.workspace.set_option(session, key, value);
        }
        self.record_backend(session, remember);
        if !switching {
            return Some(Effect::None);
        }
        if let Some(error) = self.catalog_for(session).offline.get(self.backend(session)) {
            self.view.notice = Some(error.clone());
        } else if self.capabilities(session).is_none() {
            return Some(Effect::Connect(
                self.backend(session).to_owned(),
                self.sessions()[session.index()].host.clone(),
            ));
        }
        Some(Effect::None)
    }
    pub(super) fn valid_options(
        &self,
        catalog: &Catalog,
        backend: &str,
        id: Option<SessionId>,
        options: &Settings,
    ) -> bool {
        if options.is_empty() {
            return true;
        }
        let resolved = self.preview_in(catalog, backend, id, options);
        options.iter().all(|(key, value)| {
            resolved
                .iter()
                .any(|(spec, choice)| &spec.id == key && &choice.id == value)
        })
    }

    /// What to send with a prompt. Pass on values that the backend has not
    /// listed, so that it can apply or reject them.
    pub fn settings(&self, id: SessionId) -> Settings {
        let backend = self.backend(id);
        let defaults = self.option_defaults.get(backend);
        let mut settings = defaults.map(|d| d.values.clone()).unwrap_or_default();
        if let Some(session) = self.projection.workspace.get(id) {
            settings.extend(session.meta.options.clone());
        }
        if let Some(specs) = self.catalog_for(id).options.get(backend) {
            let listed = self.options(id);
            settings.retain(|option, _| {
                !naive_core::offers(specs, option)
                    || listed
                        .iter()
                        .any(|(spec, _)| spec.strict && spec.id == *option)
            });
            for (spec, choice) in listed {
                settings
                    .entry(spec.id.clone())
                    .or_insert_with(|| choice.id.clone());
            }
        }
        settings
    }

    pub fn backend(&self, id: SessionId) -> &str {
        self.projection
            .workspace
            .get(id)
            .map_or(&self.default_backend, |s| {
                s.provider_or(self.default_for(s.host.as_deref()))
            })
    }
}
