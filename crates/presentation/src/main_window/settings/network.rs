use super::super::appearance;
use campfire_application::network_settings::{
    ActiveAdapter, Adapter, Event, LocalEndpoint, Mapping, Preferences, Request, Route, Workspace,
    binding::{AdapterFailure, ProfileBindingFailure},
    upnp::MappingFailure,
};
use iced::{
    Alignment, Element, Length,
    widget::{button, checkbox, column, container, pick_list, row, rule, scrollable, text},
};
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub struct NetworkCopy {
    pub title: &'static str,
    pub description: &'static str,
    pub bypass: &'static str,
    pub adapter_hint: &'static str,
    pub no_adapters: &'static str,
    pub adapter_failure: fn(&AdapterFailure) -> String,
    pub bypass_hint: &'static str,
    pub restart: &'static str,
    pub active_adapter: fn(&str) -> String,
    pub addresses: &'static str,
    pub shared_port_unavailable: &'static str,
    pub binding_failure: fn(&ProfileBindingFailure) -> String,
    pub mapping_pending: &'static str,
    pub mapping_unavailable: &'static str,
    pub mapping_failure: fn(&MappingFailure) -> Cow<'static, str>,
    pub private_ip: fn(&str) -> String,
    pub private_port: fn(u16) -> String,
    pub public_ip: fn(&str) -> String,
    pub public_port: fn(&str) -> String,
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
    adapters: Option<Result<Vec<Adapter>, AdapterFailure>>,
    route: Route,
    loading: bool,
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
                self.loading = false;
                self.adapters = Some(adapters);
                self.route = route;
            }
            Event::RouteChanged(route) => self.route = route,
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
        let mut page = column![text(copy.description).size(14).color(appearance::MUTED)]
            .width(Length::Fill)
            .spacing(12);

        let mut bypass = checkbox(self.draft.bypass_vpn)
            .style(appearance::fields::checkbox)
            .label(copy.bypass);
        if !self.saving {
            bypass = bypass.on_toggle(Message::Bypass);
        }
        page = page.push(bypass);
        if self.draft.bypass_vpn {
            match &self.adapters {
                Some(Ok(adapters)) if adapters.is_empty() => {
                    page = page.push(text(copy.no_adapters).size(14));
                }
                Some(Ok(adapters)) => {
                    page = page.push(
                        pick_list(
                            adapters.as_slice(),
                            self.draft.adapter.as_ref(),
                            Message::Adapter,
                        )
                        .style(appearance::fields::pick_list)
                        .menu_style(appearance::fields::pick_menu)
                        .placeholder(copy.adapter_hint)
                        .width(Length::Fill),
                    );
                }
                Some(Err(reason)) => {
                    page = page.push(
                        text((copy.adapter_failure)(reason))
                            .size(14)
                            .color(appearance::DANGER),
                    );
                }
                None => {}
            }
        }
        page = page.push(text(copy.bypass_hint).size(14).color(appearance::MUTED));
        if self.saved.bypass_vpn != self.startup.bypass_vpn
            || (self.saved.bypass_vpn && self.saved.adapter != self.startup.adapter)
        {
            page = page.push(text(copy.restart).size(14));
        }
        match &self.route.adapter {
            ActiveAdapter::Disabled => {}
            ActiveAdapter::Bound(name) => {
                page = page.push(text((copy.active_adapter)(name)).size(14));
            }
            ActiveAdapter::Failed(reason) => {
                page = page.push(
                    text((copy.adapter_failure)(reason))
                        .size(14)
                        .color(appearance::DANGER),
                );
            }
        }
        if self.loading || self.saving {
            page = page.push(text(copy.wait).size(14).color(appearance::MUTED));
        }
        if self.failed {
            page = page.push(text(copy.failed).size(14).color(appearance::DANGER));
        }

        page = page
            .push(rule::horizontal(1).style(appearance::rule_style))
            .push(text(copy.addresses).size(17));
        match &self.route.local {
            LocalEndpoint::Bound(local) => {
                let private_ip = if local.ip().is_unspecified() {
                    "—".into()
                } else {
                    local.ip().to_string()
                };
                let (public_ip, public_port) = match &self.route.mapping {
                    Some(Mapping::Active(external)) => {
                        (external.ip().to_string(), external.port().to_string())
                    }
                    _ => ("—".into(), "—".into()),
                };
                let external = column![
                    text((copy.public_ip)(&public_ip)).wrapping(text::Wrapping::WordOrGlyph),
                    text((copy.public_port)(&public_port)).wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(4);
                let internal = column![
                    text((copy.private_ip)(&private_ip)).wrapping(text::Wrapping::WordOrGlyph),
                    text((copy.private_port)(local.port())).wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(4);
                page = page.push(
                    row![external, internal]
                        .spacing(24)
                        .wrap()
                        .vertical_spacing(10),
                );
            }
            LocalEndpoint::Failed(reason) => {
                page = page.push(text((copy.binding_failure)(reason)).color(appearance::DANGER));
            }
            LocalEndpoint::Unpublished => {
                if self.adapters.is_some() {
                    page = page.push(text(copy.shared_port_unavailable));
                }
            }
        }
        match &self.route.mapping {
            Some(Mapping::Active(_)) => {}
            Some(Mapping::Waiting) => page = page.push(text(copy.mapping_pending)),
            Some(Mapping::Unavailable(reason)) => {
                page = page.push(
                    column![
                        text(copy.mapping_unavailable),
                        text((copy.mapping_failure)(reason))
                            .size(14)
                            .color(appearance::MUTED),
                    ]
                    .spacing(4),
                );
            }
            None => {}
        }
        column![
            container(
                row![
                    text(copy.title).size(21).width(Length::Fill),
                    button(copy.refresh)
                        .style(appearance::quiet)
                        .on_press_maybe(
                            (!self.loading && !self.saving).then_some(Message::Refresh)
                        ),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([16, 20]),
            scrollable(container(page).padding([0, 20]))
                .style(appearance::fields::scrollable)
                .height(Length::Fill),
            rule::horizontal(1).style(appearance::rule_style),
            container(
                row![
                    iced::widget::space::horizontal(),
                    button(copy.save)
                        .style(appearance::accent)
                        .padding([8, 14])
                        .on_press_maybe(self.can_save().then_some(Message::Save)),
                ]
                .align_y(Alignment::Center),
            )
            .padding([12, 20]),
        ]
        .height(Length::Fill)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::{network_settings::upnp::MappingReason, session::QueueUnavailable};

    #[derive(Default)]
    struct Requests(Vec<Request>);

    impl Workspace for Requests {
        fn request_network_settings(&mut self, request: Request) -> Result<(), QueueUnavailable> {
            self.0.push(request);
            Ok(())
        }
    }

    #[test]
    fn live_upnp_failures_replace_pending_status_during_a_preference_save() {
        let adapter = Adapter {
            id: "wifi".into(),
            name: "Wi-Fi".into(),
        };
        let preferences = Preferences {
            bypass_vpn: true,
            adapter: Some(adapter.clone()),
        };
        let pending = Route {
            mapping: Some(Mapping::Waiting),
            ..Route::default()
        };
        let mut panel = Panel::new(Preferences::default());
        let mut requests = Requests::default();
        panel.open(&mut requests);
        panel.apply(Event::RouteChanged(pending.clone()));
        assert!(panel.loading);
        panel.apply(Event::Refreshed {
            adapters: Ok(vec![adapter.clone()]),
            route: pending,
        });
        panel.update(&mut requests, Message::Bypass(true));
        panel.update(&mut requests, Message::Adapter(adapter.clone()));
        panel.update(&mut requests, Message::Save);

        let failed = Route {
            mapping: Some(Mapping::Unavailable(MappingFailure::Open(
                MappingReason::DiscoveryTimedOut,
            ))),
            ..Route::default()
        };
        panel.apply(Event::RouteChanged(failed.clone()));
        assert_eq!(panel.route, failed);
        assert!(panel.is_saving());
        assert_eq!(panel.draft, preferences);
        assert_eq!(panel.adapters, Some(Ok(vec![adapter])));
        assert_eq!(requests.0, [Request::Refresh, Request::Save(preferences)]);
    }
}
