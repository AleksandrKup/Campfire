//! Signed update settings and a dismissible offer for the current session.
use crate::{localization::tr, main_window::appearance};
use campfire_application::updates::{Channel, INTERVALS, Request, Snapshot, Status};
use iced::{
    Alignment, Element, Length,
    widget::{button, checkbox, column, container, pick_list, row, rule, scrollable, text},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Minutes(u16);
impl std::fmt::Display for Minutes {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&tr!(github_check_minutes, minutes = self.0))
    }
}

#[derive(Default)]
pub(super) struct Panel {
    snapshot: Option<Snapshot>,
    rejected: bool,
}

impl Panel {
    pub(super) fn apply(&mut self, snapshot: Snapshot) {
        self.snapshot = Some(snapshot);
        self.rejected = false;
    }
    pub(super) fn rejected(&mut self) {
        self.rejected = true;
    }
    pub(super) fn available(&self) -> bool {
        self.snapshot
            .is_some_and(|s| s.channel != Channel::Disabled)
    }
    pub(super) fn banner(&self) -> Option<Element<'_, Request>> {
        let state = self.snapshot?;
        let sequence = state.available?;
        let actions = row![
            text(tr!(github_update_available, sequence = sequence))
                .size(15)
                .width(Length::Fill)
                .align_x(Alignment::End),
            button(text(tr!(update_and_restart)).size(15))
                .style(appearance::quiet)
                .on_press_maybe((!state.busy).then_some(Request::InstallOffered(sequence))),
            appearance::sized_call_icon(
                appearance::Icon::Close,
                false,
                tr!(close),
                Some(Request::Dismiss(sequence)),
                24.0,
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let mut banner = column![actions].align_x(Alignment::End).width(Length::Fill);
        if self.rejected
            || matches!(
                state.status,
                Status::Busy | Status::InstallFailed | Status::DownloadFailed
            )
        {
            banner = banner.push(text(self.status(state.status)));
        }
        Some(appearance::notice_frame(banner.into()))
    }
    fn status(&self, status: Status) -> &'static str {
        if self.rejected {
            return tr!(iced_update_busy);
        }
        match status {
            Status::Busy => tr!(preparing_update),
            Status::Current => tr!(the_latest_release_is_installed),
            Status::WaitingForIdle => {
                tr!(update_downloaded_campfire_will_restart_once_calls_streams_and)
            }
            Status::CheckFailed => tr!(could_not_finish_checking_for_updates),
            Status::DownloadFailed => tr!(iced_update_download_failed),
            Status::InstallFailed => tr!(iced_update_install_failed),
            Status::SaveFailed => tr!(could_not_save_settings),
            Status::KeySaved => tr!(publisher_key_saved),
            Status::Idle | Status::InstallerStarted => "",
        }
    }
    pub(super) fn view(&self) -> Element<'_, Request> {
        let Some(state) = self.snapshot else {
            return text(tr!(preparing_update)).into();
        };
        let busy = state.busy;
        let mut body = column![text(tr!(updates)).size(21)].spacing(12);
        if state.channel == Channel::SystemPackage {
            body = body.push(text(tr!(
                campfire_was_installed_from_a_deb_package_install_the
            )));
        }
        if state.channel == Channel::Windows {
            let prefs = state.preferences;
            body = body.push(
                checkbox(prefs.startup)
                    .style(appearance::fields::checkbox)
                    .label(tr!(update_automatically_at_startup_in_internet_mode))
                    .on_toggle(move |enabled| {
                        let mut p = prefs;
                        p.startup = enabled;
                        Request::Save(p)
                    }),
            );
            body = body.push(
                checkbox(prefs.background.enabled)
                    .style(appearance::fields::checkbox)
                    .label(tr!(github_check_while_running))
                    .on_toggle(move |enabled| {
                        let mut p = prefs;
                        p.background.enabled = enabled;
                        Request::Save(p)
                    }),
            );
            if prefs.background.enabled {
                body = body.push(
                    row![
                        text(tr!(github_check_interval)),
                        pick_list(
                            INTERVALS.map(Minutes),
                            Some(Minutes(prefs.background.minutes())),
                            move |Minutes(minutes)| {
                                let mut p = prefs;
                                p.background.interval_minutes = minutes;
                                Request::Save(p)
                            }
                        )
                        .style(appearance::fields::pick_list)
                        .menu_style(appearance::fields::pick_menu)
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
            body = body.push(
                button(tr!(update_and_restart))
                    .style(appearance::accent)
                    .on_press_maybe((!busy).then_some(Request::CheckAndInstall)),
            );
        }
        if state.status != Status::Idle || self.rejected {
            body = body.push(text(self.status(state.status)).size(13));
        }
        if matches!(state.channel, Channel::Windows | Channel::Portable) {
            body = body
                .push(rule::horizontal(1).style(appearance::rule_style))
                .push(
                    text(if state.pinned {
                        tr!(choose_the_signed_manifest_in_the_folder_containing_the)
                    } else {
                        tr!(add_the_publisher_s_public_key_to_install_a)
                    })
                    .size(13)
                    .color(appearance::MUTED),
                )
                .push(
                    button(if state.pinned {
                        tr!(choose_package_and_restart)
                    } else {
                        tr!(add_publisher_key)
                    })
                    .style(appearance::quiet)
                    .on_press_maybe((!busy).then_some(Request::SelectLocal {
                        key_filter: tr!(publisher_public_key),
                        manifest_filter: tr!(campfire_update_manifest),
                    })),
                );
        }
        scrollable(container(body).padding(20))
            .style(appearance::fields::scrollable)
            .height(Length::Fill)
            .into()
    }
}
