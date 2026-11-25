//! Navigation and effects for the profile and build information screens.

use crate::{
    BuildInformationCopy, LicenseNoticesCopy, ProfileCopy, build_information, license_notices,
    profile,
};
use campfire_application::{
    build_information::{BuildInformation, ReportExporter},
    license_notices::Catalog,
    profile::{Language, Preferences, SaveError, Workspace},
};
use iced::{
    Element, Length, Subscription, Task,
    keyboard::{Event, Key, key::Named},
    widget::{button, column, container},
};

#[derive(Clone, Copy)]
pub struct SettingsCopy {
    pub profile: &'static str,
    pub close: &'static str,
    pub build: BuildInformationCopy,
    pub licenses: LicenseNoticesCopy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Screen {
    Profile,
    BuildInformation,
    Licenses,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Open(Screen),
    Close,
    Profile(profile::FormMessage),
    BuildInformation(build_information::Message),
    Licenses(license_notices::Message),
}

pub(super) struct Panels<Exporter> {
    screen: Option<Screen>,
    profile: profile::Form,
    build_information: build_information::Page,
    licenses: license_notices::Page,
    exporter: Exporter,
    copy: SettingsCopy,
}

impl<Exporter> Panels<Exporter> {
    pub(super) fn new(
        preferences: Preferences,
        profile_copy: [ProfileCopy; 2],
        information: fn() -> &'static BuildInformation,
        license_catalog: fn() -> &'static Catalog,
        exporter: Exporter,
        copy: SettingsCopy,
    ) -> Self {
        Self {
            screen: None,
            profile: profile::Form::new(preferences, profile_copy),
            build_information: build_information::Page::new(information, copy.build),
            licenses: license_notices::Page::new(license_catalog, copy.licenses),
            exporter,
            copy,
        }
    }

    pub(super) fn set_copy(&mut self, copy: SettingsCopy) {
        self.copy = copy;
        self.build_information.set_copy(copy.build);
        self.licenses.set_copy(copy.licenses);
    }

    pub(super) fn is_open(&self) -> bool {
        self.screen.is_some()
    }

    pub(super) fn is_writing(&self) -> bool {
        self.profile.is_saving() || self.build_information.is_saving() || self.licenses.is_saving()
    }

    pub(super) fn open_profile(&mut self) -> Task<Message> {
        self.screen = Some(Screen::Profile);
        profile::focus()
    }

    pub(super) fn poll_profile(
        &mut self,
        workspace: &mut impl Workspace,
    ) -> Option<Result<Language, SaveError>> {
        let result = workspace.poll_preferences_save()?;
        self.profile
            .complete_save(result.is_ok())
            .then(|| result.map(|()| self.profile.saved_language()))
    }

    pub(super) fn profile_name(&self) -> &str {
        self.profile.saved_name()
    }

    pub(super) fn view(&self) -> Option<Element<'_, Message>> {
        Some(match self.screen? {
            Screen::Profile => container(
                column![
                    button(self.copy.close).on_press(Message::Close),
                    self.profile.view().map(Message::Profile),
                ]
                .max_width(540)
                .width(Length::Fill)
                .spacing(12),
            )
            .padding(24)
            .center_x(Length::Fill)
            .into(),
            Screen::BuildInformation => {
                self.build_information.view().map(Message::BuildInformation)
            }
            Screen::Licenses => self.licenses.view().map(Message::Licenses),
        })
    }
}

impl<Exporter: ReportExporter> Panels<Exporter> {
    pub(super) fn update(
        &mut self,
        workspace: &mut impl Workspace,
        message: Message,
    ) -> Task<Message> {
        match message {
            Message::Open(Screen::Profile) if !self.is_open() => return self.open_profile(),
            Message::Open(Screen::BuildInformation) if !self.is_open() => {
                self.screen = Some(Screen::BuildInformation);
            }
            Message::Open(Screen::Licenses) if !self.is_open() => {
                self.screen = Some(Screen::Licenses)
            }
            Message::Close => {
                if self.screen.take() == Some(Screen::Profile) {
                    self.profile.reset_draft();
                }
            }
            Message::Profile(message) if self.screen == Some(Screen::Profile) => {
                if let Some(preferences) = self.profile.update(message)
                    && workspace.save_preferences(preferences).is_err()
                {
                    self.profile.complete_save(false);
                }
            }
            Message::BuildInformation(build_information::Message::Close)
                if self.screen == Some(Screen::BuildInformation) =>
            {
                self.screen = None;
            }
            Message::BuildInformation(message)
                if self.screen == Some(Screen::BuildInformation)
                    || matches!(message, build_information::Message::Exported(_)) =>
            {
                return self
                    .build_information
                    .update(&self.exporter, message)
                    .map(Message::BuildInformation);
            }
            Message::Licenses(license_notices::Message::Close)
                if self.screen == Some(Screen::Licenses) =>
            {
                self.screen = None;
            }
            Message::Licenses(message)
                if self.screen == Some(Screen::Licenses)
                    || matches!(message, license_notices::Message::Saved(_)) =>
            {
                return self
                    .licenses
                    .update(message, &self.exporter)
                    .map(Message::Licenses);
            }
            _ => {}
        }
        Task::none()
    }
}

pub(super) fn shortcuts() -> Subscription<Message> {
    iced::event::listen_with(|event, _, _| match event {
        iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Named(Named::Escape),
            repeat: false,
            ..
        }) => Some(Message::Close),
        _ => None,
    })
}
