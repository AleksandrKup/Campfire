use super::super::appearance;
use campfire_application::network_settings::{
    Adapter, Event, Mapping, Preferences, Request, Route, Workspace,
};
use iced::{
    Element, Length,
    widget::{button, checkbox, column, container, pick_list, row, scrollable, text},
};

#[derive(Clone, Copy)]
pub struct NetworkCopy {
    pub title: &'static str,
    pub description: &'static str,
    pub bypass: &'static str,
    pub adapter_hint: &'static str,
    pub no_adapters: &'static str,
    pub adapter_failed: &'static str,
    pub bypass_hint: &'static str,
    pub restart: &'static str,
    pub active_adapter: fn(&str) -> String,
    pub unavailable_adapter: &'static str,
    pub addresses: &'static str,
    pub shared_port_unavailable: &'static str,
    pub mapping_pending: &'static str,
    pub mapping_unavailable: &'static str,
    pub private_ip: fn(&str) -> String,
    pub private_port: fn(u16) -> String,
    pub public_ip: fn(&str) -> String,
    pub public_port: fn(u16) -> String,
    pub refresh: &'static str,
    pub save: &'static str,
    pub wait: &'static str,
    pub failed: &'static str,
}

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    Refresh,
    Bypass(bool),
    Adapter(Adapter),
    Save,
}

pub(super) struct Panel {
    startup: Preferences,
    saved: Preferences,
    draft: Preferences,
    adapters: Option<Vec<Adapter>>,
    route: Route,
    loading: bool,
    loaded: bool,
    saving: bool,
    failed: bool,
}

impl Panel {
    pub(super) fn new(preferences: Preferences) -> Self {
        Self {
            startup: preferences.clone(),
            draft: preferences.clone(),
            saved: preferences,
            adapters: None,
            route: Route::default(),
            loading: false,
            loaded: false,
            saving: false,
            failed: false,
        }
    }

    pub(super) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(super) fn open(&mut self, workspace: &mut impl Workspace) {
        self.update(workspace, Message::Refresh);
    }

    pub(super) fn reset(&mut self) {
        if !self.saving {
            self.draft.clone_from(&self.saved);
            self.failed = false;
        }
    }

    pub(super) fn apply(&mut self, event: Event) {
        match event {
            Event::Refreshed { adapters, route } => {
                self.loaded = true;
                self.loading = false;
                self.adapters = adapters;
                self.route = route;
            }
            Event::Saved(preferences) => {
                self.saving = false;
                self.saved = preferences;
            }
            Event::SaveFailed => {
                self.saving = false;
                self.failed = true;
            }
        }
    }

    fn can_save(&self) -> bool {
        !self.saving
            && self.draft != self.saved
            && (!self.draft.bypass_vpn || self.draft.adapter.is_some())
    }

    pub(super) fn update(&mut self, workspace: &mut impl Workspace, message: Message) {
        if self.saving {
            return;
        }
        self.failed = false;
        match message {
            Message::Refresh if !self.loading => {
                self.loading = workspace.request_network_settings(Request::Refresh).is_ok();
                self.failed = !self.loading;
            }
            Message::Bypass(enabled) => self.draft.bypass_vpn = enabled,
            Message::Adapter(adapter) => self.draft.adapter = Some(adapter),
            Message::Save if self.can_save() => {
                self.saving = workspace
                    .request_network_settings(Request::Save(self.draft.clone()))
                    .is_ok();
                self.failed = !self.saving;
            }
            _ => {}
        }
    }

    pub(super) fn view(&self, copy: NetworkCopy) -> Element<'_, Message> {
        let mut page = column![text(copy.title).size(21), text(copy.description).size(14)]
            .width(Length::Fill)
            .spacing(12);

        let mut bypass = checkbox(self.draft.bypass_vpn).label(copy.bypass);
        if !self.saving {
            bypass = bypass.on_toggle(Message::Bypass);
        }
        page = page.push(bypass);
        if self.draft.bypass_vpn {
            if let Some(adapters) = &self.adapters {
                if adapters.is_empty() {
                    page = page.push(text(copy.no_adapters).size(14));
                } else {
                    page = page.push(
                        pick_list(
                            adapters.as_slice(),
                            self.draft.adapter.as_ref(),
                            Message::Adapter,
                        )
                        .placeholder(copy.adapter_hint)
                        .width(Length::Fill),
                    );
                }
            } else if self.loaded {
                page = page.push(text(copy.adapter_failed).size(14).color(appearance::DANGER));
            }
        }
        page = page.push(text(copy.bypass_hint).size(14).color(appearance::MUTED));
        if self.saved.bypass_vpn != self.startup.bypass_vpn
            || (self.saved.bypass_vpn && self.saved.adapter != self.startup.adapter)
        {
            page = page.push(text(copy.restart).size(14));
        }
        if let Some(name) = &self.route.active_adapter {
            page = page.push(text((copy.active_adapter)(name)).size(14));
        }
        if self.route.adapter_unavailable {
            page = page.push(
                text(copy.unavailable_adapter)
                    .size(14)
                    .color(appearance::DANGER),
            );
        }
        page = page.push(
            row![
                button(copy.save)
                    .style(appearance::accent)
                    .on_press_maybe(self.can_save().then_some(Message::Save)),
                button(copy.refresh)
                    .style(appearance::quiet)
                    .on_press_maybe((!self.loading && !self.saving).then_some(Message::Refresh)),
            ]
            .spacing(8),
        );
        if self.loading || self.saving {
            page = page.push(text(copy.wait).size(14).color(appearance::MUTED));
        }
        if self.failed {
            page = page.push(text(copy.failed).size(14).color(appearance::DANGER));
        }

        page = page.push(text(copy.addresses).size(17));
        if let Some(local) = self.route.local {
            let private_ip = if local.ip().is_unspecified() {
                "—".into()
            } else {
                local.ip().to_string()
            };
            page = page
                .push(text((copy.private_ip)(&private_ip)))
                .push(text((copy.private_port)(local.port())));
        } else if self.loaded {
            page = page.push(text(copy.shared_port_unavailable));
        }
        match self.route.mapping {
            Some(Mapping::Active(external)) => {
                page = page
                    .push(text((copy.public_ip)(&external.ip().to_string())))
                    .push(text((copy.public_port)(external.port())));
            }
            Some(Mapping::Waiting) => page = page.push(text(copy.mapping_pending)),
            Some(Mapping::Unavailable) => page = page.push(text(copy.mapping_unavailable)),
            None => {}
        }
        scrollable(container(page).padding(20))
            .height(Length::Fill)
            .into()
    }
}
