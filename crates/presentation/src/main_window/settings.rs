//! Settings dialog, tab navigation and effects.

mod avatar;
mod backup;
mod devices;
mod diagnostics;
mod game_activity;
pub use game_activity::Copy as GameActivityCopy;
mod interface;
mod network;
mod notifications;
mod retention;
mod status;
mod steam_name;
mod storage;
mod updates;
mod voice;

pub use avatar::AvatarCopy;
pub use backup::BackupCopy;
pub use interface::InterfaceCopy;
pub use network::NetworkCopy;
pub use notifications::NotificationCopy;
pub use retention::RetentionCopy;
pub use status::StatusCopy;
pub use storage::StorageCopy;
pub use voice::VoiceSettingsCopy;

use super::{Visibility, appearance};
use crate::{
    BuildInformationCopy, LicenseNoticesCopy, ProfileCopy, build_information, license_notices,
    profile,
};
use campfire_application::{
    build_information::{BuildInformation, ReportExporter},
    history::retention::{Event as RetentionEvent, Workspace as RetentionWorkspace},
    license_notices::Catalog,
    network_settings::{self, Workspace as NetworkWorkspace},
    notifications::{self as attention, Workspace as NotificationWorkspace},
    profile::{
        Avatar, Language, Preferences, SaveError, Workspace,
        avatar_settings::Workspace as AvatarWorkspace, backup::Workspace as BackupWorkspace,
        preferences::InterfacePreferences, status::Preferences as StatusPreferences,
    },
    storage::Workspace as StorageWorkspace,
    voice::settings::{Preferences as VoicePreferences, Workspace as VoiceWorkspace},
};
use iced::{
    Alignment, Element, Font, Length, Subscription, Task, Theme, font,
    widget::{Scrollable, button, column, container, row, rule, scrollable, space, text},
};

#[derive(Clone, Copy)]
pub struct SettingsCopy {
    pub title: &'static str,
    pub profile: &'static str,
    pub interface_tab: &'static str,
    pub storage_title: &'static str,
    pub close: &'static str,
    pub interface: InterfaceCopy,
    pub avatar: AvatarCopy,
    pub backup: BackupCopy,
    pub network: NetworkCopy,
    pub notifications: NotificationCopy,
    pub retention: RetentionCopy,
    pub status: StatusCopy,
    pub game_activity: GameActivityCopy,
    pub voice: VoiceSettingsCopy,
    pub storage: StorageCopy,
    pub build: BuildInformationCopy,
    pub licenses: LicenseNoticesCopy,
}

pub struct SettingsSetup {
    pub identity: Preferences,
    pub status: StatusPreferences,
    pub game_activity: campfire_application::profile::game_activity::Preferences,
    pub desktop_ui: std::sync::Arc<dyn campfire_application::desktop::DesktopUi>,
    pub interface: InterfacePreferences,
    pub network: network_settings::Preferences,
    pub notifications: attention::Preferences,
    pub voice: VoicePreferences,
    pub storage: Box<dyn StorageWorkspace>,
    pub profile_copy: [ProfileCopy; 2],
    pub build_information: fn() -> &'static BuildInformation,
    pub license_catalog: fn() -> &'static Catalog,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Screen {
    Profile,
    Interface,
    Network,
    Voice,
    Notifications,
    Updates,
    Backup,
    Devices,
    Storage,
    BuildInformation,
    Diagnostics,
    Licenses,
}

fn voice_meter_visible(screen: Option<Screen>, tray: &Visibility) -> bool {
    screen == Some(Screen::Voice) && !tray.is_hidden()
}

impl Screen {
    const GROUPS: [&[Self]; 4] = [
        &[Self::Profile, Self::Voice, Self::Notifications],
        &[Self::Interface, Self::Network, Self::Updates],
        &[Self::Devices, Self::Storage, Self::Backup],
        &[Self::Diagnostics, Self::BuildInformation, Self::Licenses],
    ];

    fn label(self, copy: SettingsCopy) -> &'static str {
        match self {
            Self::Profile => copy.profile,
            Self::Interface => copy.interface_tab,
            Self::Network => copy.network.title,
            Self::Notifications => crate::localization::tr!(settings_tab_notifications),
            Self::Updates => crate::localization::tr!(updates),
            Self::Backup => crate::localization::tr!(settings_tab_backup),
            Self::Devices => crate::localization::tr!(devices_title),
            Self::Voice => copy.voice.title,
            Self::Storage => copy.storage_title,
            Self::BuildInformation => copy.build.title,
            Self::Diagnostics => crate::localization::tr!(diagnostics),
            Self::Licenses => crate::localization::tr!(settings_tab_licenses),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Open(Screen),
    Select(Screen),
    Close,
    Profile(profile::FormMessage),
    ImportSteamName,
    SteamNameLoaded(u64, Option<String>),
    ToggleStartup,
    Status(status::Message),
    QuickStatus(campfire_application::profile::status::Mode),
    GameActivity(game_activity::Message),
    Interface(interface::Message),
    Overlay(super::game_overlay::Action),
    Avatar(avatar::Message),
    Backup(backup::Message),
    Devices(devices::Message),
    Network(network::Message),
    Notifications(notifications::Message),
    Updates(campfire_application::updates::Request),
    Retention(retention::Message),
    Voice(voice::Message),
    Storage(storage::Message),
    BuildInformation(build_information::Message),
    Diagnostics(diagnostics::Message),
    Licenses(license_notices::Message),
}

impl Message {
    pub(super) fn confirms_restore(&self) -> bool {
        matches!(self, Self::Backup(backup::Message::ConfirmRestore))
    }
}

pub(super) struct Panels<Exporter> {
    desktop_ui: std::sync::Arc<dyn campfire_application::desktop::DesktopUi>,
    steam_name: steam_name::Import,
    screen: Option<Screen>,
    profile: profile::Form,
    status: status::Panel,
    game_activity: game_activity::Panel,
    interface: interface::Editor,
    avatar: avatar::Panel,
    backup: backup::Panel,
    devices: devices::Panel,
    network: network::Panel,
    notifications: notifications::Panel,
    updates: updates::Panel,
    retention: retention::Panel,
    voice: voice::Panel,
    storage: storage::Panel,
    storage_workspace: Box<dyn StorageWorkspace>,
    build_information: build_information::Page,
    diagnostics: diagnostics::Panel,
    licenses: license_notices::Page,
    exporter: Exporter,
    copy: SettingsCopy,
}

impl<Exporter> Panels<Exporter> {
    pub(super) fn new(setup: SettingsSetup, exporter: Exporter, copy: SettingsCopy) -> Self {
        Self {
            desktop_ui: setup.desktop_ui.clone(),
            steam_name: steam_name::Import::default(),
            screen: None,
            profile: profile::Form::new(setup.identity, setup.profile_copy),
            status: status::Panel::new(setup.status),
            game_activity: game_activity::Panel::new(setup.game_activity, setup.desktop_ui),
            interface: interface::Editor::new(setup.interface),
            avatar: avatar::Panel::default(),
            backup: backup::Panel::new(copy.backup),
            devices: devices::Panel::default(),
            network: network::Panel::new(setup.network),
            notifications: notifications::Panel::new(setup.notifications),
            updates: Default::default(),
            retention: retention::Panel::default(),
            voice: voice::Panel::new(setup.voice, copy.voice),
            storage: storage::Panel::default(),
            storage_workspace: setup.storage,
            build_information: build_information::Page::new(setup.build_information, copy.build),
            diagnostics: diagnostics::Panel::default(),
            licenses: license_notices::Page::new(setup.license_catalog, copy.licenses),
            exporter,
            copy,
        }
    }

    pub(super) fn set_copy(&mut self, copy: SettingsCopy) {
        self.copy = copy;
        self.voice.set_copy(copy.voice);
        self.backup.set_copy(copy.backup);
        self.build_information.set_copy(copy.build);
        self.licenses.set_copy(copy.licenses);
    }

    pub(super) fn is_open(&self) -> bool {
        self.screen.is_some() || self.devices.away
    }

    pub(super) fn with_session_away(mut self, away: bool) -> Self {
        self.devices.away = away;
        self
    }

    pub(super) fn standby(&self) -> Option<Element<'_, Message>> {
        self.devices.away.then(|| {
            let card = container(self.devices.view().map(Message::Devices))
                .padding(26)
                .style(appearance::dialog)
                .max_width(622);
            container(
                settings_scroll(container(card).center_x(Length::Fill)).height(Length::Shrink),
            )
            .center(Length::Fill)
            .padding(24)
            .into()
        })
    }

    pub(super) fn poll_handoff(&mut self, workspace: &mut impl BackupWorkspace) -> bool {
        self.devices.poll(workspace)
    }

    pub(super) fn is_writing(&self) -> bool {
        self.is_saving_profile()
            || self.voice.is_saving()
            || self.avatar.is_busy()
            || self.backup.is_writing()
            || self.devices.moving()
            || self.network.is_saving()
            || self.notifications.is_saving()
            || self.retention.is_saving()
            || self.storage.is_removing()
            || self.build_information.is_saving()
            || self.diagnostics.is_saving()
            || self.licenses.is_saving()
    }

    pub(super) fn talk_binding(
        &self,
    ) -> Option<campfire_application::profile::preferences::TalkShortcut> {
        self.voice.talk_binding()
    }

    pub(super) fn set_in_voice(&mut self, in_voice: bool) {
        self.voice.set_in_voice(in_voice);
    }

    pub(super) fn cancel_microphone_check(&mut self) {
        self.voice.cancel_monitor();
    }

    pub(super) fn needs_poll(&self, tray: &Visibility) -> bool {
        self.is_saving_profile()
            || self
                .voice
                .needs_poll(voice_meter_visible(self.screen, tray))
            || self.avatar.is_busy()
            || self.backup.is_pending()
            || self.devices.pending()
            || self.backup.is_scheduled()
            || self.storage.is_busy()
    }

    fn is_saving_profile(&self) -> bool {
        self.profile.is_saving()
            || self.status.is_saving()
            || self.interface.is_saving()
            || self.game_activity.is_saving()
    }

    pub(super) fn apply_retention(&mut self, event: RetentionEvent) {
        self.retention.apply(event);
    }

    pub(super) fn apply_update(&mut self, snapshot: campfire_application::updates::Snapshot) {
        self.updates.apply(snapshot);
    }
    pub(super) fn update_banner(&self) -> Option<Element<'_, Message>> {
        self.updates
            .banner()
            .map(|banner| banner.map(Message::Updates))
    }
    pub(super) fn apply_network(&mut self, event: network_settings::Event) {
        self.network.apply(event);
    }

    pub(super) fn apply_notifications(&mut self, event: attention::Event) {
        self.notifications.apply(event);
    }

    pub(super) fn notification_preferences(&self) -> attention::Preferences {
        self.notifications.preferences()
    }

    pub(super) fn allows_notifications(&self) -> bool {
        self.status.mode().allows_ringtone()
    }

    pub(super) fn poll_avatar(
        &mut self,
        workspace: &mut impl AvatarWorkspace,
    ) -> Option<Option<Avatar>> {
        self.avatar.poll(workspace)
    }

    pub(super) fn poll_backup(&mut self, workspace: &mut impl BackupWorkspace) -> bool {
        self.backup.poll(workspace)
    }

    pub(super) fn restore_is_scheduled(&self) -> bool {
        self.backup.is_scheduled()
    }

    pub(super) fn report_restore_failed(&mut self) {
        self.backup.report_restore_failed();
    }

    pub(super) fn open_profile(&mut self) -> Task<Message> {
        if self.screen == Some(Screen::Voice) {
            self.voice.close();
        }
        self.screen = Some(Screen::Profile);
        profile::focus()
    }

    pub(super) fn poll_profile(
        &mut self,
        workspace: &mut impl Workspace,
    ) -> Option<Result<Language, SaveError>> {
        self.status.poll(workspace);
        self.game_activity.poll(workspace);
        if let Some(result) = workspace.poll_interface_preferences_save() {
            self.interface.complete_save(result.is_ok());
        }
        let result = workspace.poll_preferences_save()?;
        self.profile
            .complete_save(result.is_ok())
            .then(|| result.map(|()| self.profile.saved_language()))
    }

    pub(super) fn poll_voice(&mut self, workspace: &mut impl VoiceWorkspace, tray: &Visibility) {
        self.voice
            .poll(workspace, voice_meter_visible(self.screen, tray));
    }

    pub(super) fn set_playing_game(&mut self, title: Option<String>, error: Option<String>) {
        self.game_activity.set_playing(title, error);
    }

    pub(super) fn poll_storage(&mut self) -> Option<String> {
        self.storage.poll(self.storage_workspace.as_mut())
    }

    pub(super) fn profile_name(&self) -> &str {
        self.profile.saved_name()
    }

    pub(super) fn profile_language(&self) -> Language {
        self.profile.saved_language()
    }

    pub(super) fn profile_status(&self) -> &'static str {
        self.copy.status.mode(self.status.mode())
    }

    pub(super) fn quick_status(&self) -> (campfire_application::profile::status::Mode, &str, bool) {
        (
            self.status.mode(),
            self.status.saved_text(),
            !self.is_saving_profile(),
        )
    }

    pub(super) fn interface_preferences(&self) -> InterfacePreferences {
        self.interface.preferences()
    }

    pub(super) fn theme(&self) -> &Theme {
        self.interface.theme()
    }

    pub(super) fn view<'a>(
        &'a self,
        account_avatar: Option<&appearance::DisplayAvatar>,
        overlay: &'a super::game_overlay::Panel,
        overlay_copy: super::OverlayCopy,
        tray_available: bool,
        startup_enabled: bool,
        startup_changing: bool,
    ) -> Option<Element<'a, Message>> {
        let screen = self.screen?;
        let copy = self.copy;
        let group_titles = [
            crate::localization::tr!(settings_group_personal),
            crate::localization::tr!(settings_group_application),
            crate::localization::tr!(settings_group_data),
            crate::localization::tr!(settings_group_information),
        ];
        let navigation = Screen::GROUPS
            .into_iter()
            .zip(group_titles)
            .enumerate()
            .fold(column![], |mut groups, (index, (items, title))| {
                if index != 0 {
                    groups = groups.push(
                        container(rule::horizontal(1).style(appearance::rule_style))
                            .padding([8, 8]),
                    );
                }
                let tabs = items
                    .iter()
                    .copied()
                    .filter(|item| *item != Screen::Updates || self.updates.available())
                    .fold(
                        column![
                            container(
                                text(title.to_uppercase())
                                    .size(12)
                                    .font(Font {
                                        weight: font::Weight::Semibold,
                                        ..Font::DEFAULT
                                    })
                                    .color(appearance::MUTED)
                            )
                            .padding(iced::Padding::new(0.0).left(8).bottom(4))
                        ]
                        .spacing(2),
                        |tabs, item| {
                            tabs.push(
                                button(text(item.label(copy)).size(14))
                                    .padding([6, 12])
                                    .style(if item == screen {
                                        appearance::navigation_selection
                                    } else {
                                        appearance::link
                                    })
                                    .width(Length::Fill)
                                    .on_press_maybe(
                                        (item != screen && !self.backup.is_restoring())
                                            .then_some(Message::Select(item)),
                                    ),
                            )
                        },
                    );
                groups.push(tabs)
            });
        let body = match screen {
            Screen::Profile => settings_scroll(
                column![
                    self.profile.view().map(Message::Profile),
                    button(crate::localization::tr!(profile_import_steam_name))
                        .style(appearance::link)
                        .on_press_maybe(
                            (!self.steam_name.pending() && !self.is_saving_profile())
                                .then_some(Message::ImportSteamName)
                        ),
                    text(if self.steam_name.failed() {
                        crate::localization::tr!(profile_steam_name_unavailable)
                    } else {
                        ""
                    })
                    .size(12)
                    .color(appearance::DANGER),
                    rule::horizontal(1).style(appearance::rule_style),
                    self.avatar
                        .view(self.profile.saved_name(), account_avatar, copy.avatar)
                        .map(Message::Avatar),
                    rule::horizontal(1).style(appearance::rule_style),
                    self.status.view(copy.status).map(Message::Status),
                    rule::horizontal(1).style(appearance::rule_style),
                    self.game_activity
                        .view(
                            copy.game_activity,
                            self.status.mode()
                                == campfire_application::profile::status::Mode::Invisible
                        )
                        .map(Message::GameActivity),
                ]
                .spacing(16)
                .padding(20),
            )
            .into(),
            Screen::Interface => settings_scroll(
                column![
                    self.interface
                        .view(copy.interface, tray_available)
                        .map(Message::Interface),
                    iced::widget::checkbox(startup_enabled)
                        .label(crate::localization::tr!(iced_tray_startup))
                        .style(appearance::fields::checkbox)
                        .on_toggle_maybe((!startup_changing).then_some(|_| Message::ToggleStartup)),
                    rule::horizontal(1).style(appearance::rule_style),
                    overlay.settings(overlay_copy),
                    super::local_shortcuts::help(self.talk_binding()),
                ]
                .spacing(16)
                .padding(20),
            )
            .into(),
            Screen::Voice => self.voice.view().map(Message::Voice),
            Screen::Updates => self.updates.view().map(Message::Updates),
            Screen::Storage => settings_scroll(
                column![
                    self.retention.view(copy.retention).map(Message::Retention),
                    rule::horizontal(1).style(appearance::rule_style),
                    self.storage.contents(copy.storage).map(Message::Storage),
                ]
                .spacing(16)
                .padding(20),
            )
            .into(),
            Screen::Backup => {
                settings_scroll(container(self.backup.view().map(Message::Backup)).padding(20))
                    .into()
            }
            Screen::Devices => {
                settings_scroll(container(self.devices.view().map(Message::Devices)).padding(20))
                    .into()
            }
            Screen::Network => self.network.view(copy.network).map(Message::Network),
            Screen::Notifications => self
                .notifications
                .view(copy.notifications)
                .map(Message::Notifications),
            Screen::BuildInformation => {
                self.build_information.view().map(Message::BuildInformation)
            }
            Screen::Diagnostics => self.diagnostics.view().map(Message::Diagnostics),
            Screen::Licenses => self.licenses.view().map(Message::Licenses),
        };

        Some(
            container(column![
                container(
                    row![
                        appearance::icon(
                            appearance::Icon::Settings,
                            22.0,
                            self.theme().palette().primary
                        ),
                        text(copy.title).size(20).font(iced::Font {
                            weight: iced::font::Weight::Semibold,
                            ..iced::Font::DEFAULT
                        }),
                        space::horizontal(),
                        appearance::icon_button(
                            appearance::Icon::Close,
                            appearance::MUTED,
                            copy.close,
                            (!self.backup.is_restoring()).then_some(Message::Close),
                        ),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center)
                )
                .padding([12, 20])
                .width(Length::Fill)
                .style(|theme| {
                    appearance::surface(theme).border(iced::border::rounded(iced::border::top(16)))
                }),
                rule::horizontal(1).style(appearance::rule_style),
                row![
                    container(settings_scroll(navigation).direction(
                        scrollable::Direction::Vertical(appearance::fields::sidebar_scrollbar(),)
                    ))
                    .padding(12)
                    .width(184)
                    .height(Length::Fill)
                    .style(
                        |theme| appearance::sidebar(theme).border(iced::border::rounded(
                            iced::border::bottom_left(appearance::DIALOG_RADIUS)
                        ))
                    ),
                    rule::vertical(1).style(appearance::rule_style),
                    container(body)
                        .padding(iced::Padding::new(0.0).bottom(12).right(8))
                        .width(Length::Fill)
                        .height(Length::Fill),
                ]
                .height(Length::Fill),
            ])
            .width(Length::Fill)
            .height(Length::Fill)
            .max_width(856)
            .max_height(610)
            .clip(true)
            .style(appearance::dialog)
            .into(),
        )
    }
}

impl<Exporter: ReportExporter> Panels<Exporter> {
    pub(super) fn update(
        &mut self,
        workspace: &mut (
                 impl campfire_application::room::RoomWorkspace
                 + Workspace
                 + VoiceWorkspace
                 + AvatarWorkspace
                 + BackupWorkspace
                 + NetworkWorkspace
                 + NotificationWorkspace
                 + RetentionWorkspace
             ),
        message: Message,
        loaded_messages_count: usize,
    ) -> Task<Message> {
        if let Message::Devices(action) = message {
            if self.devices.away || self.screen == Some(Screen::Devices) {
                return self.devices.update(workspace, action).map(Message::Devices);
            }
            return Task::none();
        }
        if self.devices.away || self.devices.moving() {
            return Task::none();
        }
        if let Message::Diagnostics(message) = message {
            if message.is_completion()
                || (self.screen == Some(Screen::Diagnostics) && !self.backup.is_restoring())
            {
                return self
                    .diagnostics
                    .update(workspace, message, loaded_messages_count)
                    .map(Message::Diagnostics);
            }
            return Task::none();
        }
        if self.backup.is_restoring() {
            return Task::none();
        }
        match message {
            Message::ImportSteamName
                if self.screen == Some(Screen::Profile)
                    && !self.steam_name.pending()
                    && !self.is_saving_profile() =>
            {
                let Some(generation) = self.steam_name.begin(&self.profile) else {
                    return Task::none();
                };
                let desktop = self.desktop_ui.clone();
                let (send, receive) = iced::futures::channel::oneshot::channel();
                let _ = std::thread::Builder::new()
                    .name("campfire-steam-name".into())
                    .spawn(move || {
                        let _ = send.send(desktop.steam_name());
                    });
                return Task::perform(async { receive.await.ok().flatten() }, move |name| {
                    Message::SteamNameLoaded(generation, name)
                });
            }
            Message::SteamNameLoaded(generation, name) => {
                if let Some(preferences) = self.steam_name.complete(
                    generation,
                    name,
                    self.screen == Some(Screen::Profile),
                    &mut self.profile,
                ) && workspace.save_preferences(preferences).is_err()
                {
                    self.profile.complete_save(false);
                }
            }
            Message::Updates(request) => {
                if workspace.request_update(request).is_err() {
                    self.updates.rejected();
                }
            }
            Message::Open(screen) if !self.is_open() => return self.select(workspace, screen),
            Message::Select(screen) if self.is_open() => return self.select(workspace, screen),
            Message::Close => self.close(workspace),
            Message::Profile(message)
                if self.screen == Some(Screen::Profile) && !self.is_saving_profile() =>
            {
                if let Some(preferences) = self.profile.update(message)
                    && workspace.save_preferences(preferences).is_err()
                {
                    self.profile.complete_save(false);
                }
            }
            Message::Status(message)
                if self.screen == Some(Screen::Profile) && !self.is_saving_profile() =>
            {
                self.status.update(workspace, message);
            }
            Message::QuickStatus(mode) if !self.is_open() && !self.is_saving_profile() => {
                self.status.set_mode(workspace, mode);
            }
            Message::GameActivity(message)
                if matches!(message, game_activity::Message::Picked(_))
                    || (self.screen == Some(Screen::Profile) && !self.is_saving_profile()) =>
            {
                return self
                    .game_activity
                    .update(workspace, message, self.copy.game_activity)
                    .map(Message::GameActivity);
            }
            Message::Interface(message)
                if (self.screen == Some(Screen::Interface) || message.is_zoom())
                    && !self.is_saving_profile() =>
            {
                if let Some(preferences) = self.interface.update(message)
                    && workspace.save_interface_preferences(preferences).is_err()
                {
                    self.interface.complete_save(false);
                }
            }
            Message::Avatar(message) if self.screen == Some(Screen::Profile) => {
                self.avatar.update(workspace, message);
            }
            Message::Backup(message) if self.screen == Some(Screen::Backup) => {
                self.backup.update(workspace, message);
            }
            Message::Network(message) if self.screen == Some(Screen::Network) => {
                self.network.update(workspace, message);
            }
            Message::Notifications(message) if self.screen == Some(Screen::Notifications) => {
                self.notifications.update(workspace, message);
            }
            Message::Retention(message) if self.screen == Some(Screen::Storage) => {
                self.retention.update(workspace, message);
            }
            Message::Voice(message) if self.screen == Some(Screen::Voice) => {
                self.voice.update(workspace, message);
            }
            Message::Storage(message) if self.screen == Some(Screen::Storage) => {
                self.storage
                    .update(self.storage_workspace.as_mut(), message);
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

    fn close(&mut self, workspace: &mut impl BackupWorkspace) {
        self.devices.close(workspace);
        self.steam_name.cancel();
        self.backup.close(workspace);
        self.network.reset();
        self.notifications.reset();
        self.retention.dismiss_confirmation();
        self.screen = None;
        self.profile.reset_draft();
        self.status.reset();
        self.voice.close();
        self.storage.dismiss_confirmation();
    }

    fn select(
        &mut self,
        workspace: &mut (impl VoiceWorkspace + BackupWorkspace + NetworkWorkspace),
        screen: Screen,
    ) -> Task<Message> {
        if screen != Screen::Profile {
            self.steam_name.cancel();
        }
        if self.screen == Some(Screen::Voice) {
            self.voice.close();
        }
        if self.screen == Some(Screen::Backup) {
            self.backup.close(workspace);
        }
        if self.screen == Some(Screen::Devices) && screen != Screen::Devices {
            self.devices.close(workspace);
        }
        self.retention.dismiss_confirmation();
        self.storage.dismiss_confirmation();
        self.screen = Some(screen);
        match screen {
            Screen::Profile => profile::focus(),
            Screen::Voice => {
                self.voice.open(workspace);
                Task::none()
            }
            Screen::Network => {
                self.network.open(workspace);
                Task::none()
            }
            #[cfg(windows)]
            Screen::Backup => {
                self.backup.open(workspace);
                Task::none()
            }
            Screen::Storage => {
                self.storage.open(self.storage_workspace.as_mut());
                Task::none()
            }
            _ => Task::none(),
        }
    }
}

fn settings_scroll<'a>(content: impl Into<Element<'a, Message>>) -> Scrollable<'a, Message> {
    scrollable(content)
        .style(appearance::fields::scrollable)
        .height(Length::Fill)
}

pub(super) fn zoom_shortcuts(
    talk: Option<campfire_application::profile::preferences::TalkShortcut>,
) -> Subscription<Message> {
    interface::zoom_shortcuts(talk).map(Message::Interface)
}
