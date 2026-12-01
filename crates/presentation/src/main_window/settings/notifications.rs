use super::super::appearance;
use campfire_application::notifications::{Event, Kind, Preferences, Request, Sound, Workspace};
use iced::{
    Alignment, Element, Length,
    widget::{button, checkbox, column, container, row, rule, scrollable, slider, text},
};

#[derive(Clone, Copy)]
pub struct NotificationCopy {
    pub title: &'static str,
    pub show_desktop: &'static str,
    pub messages: &'static str,
    pub mentions_only: &'static str,
    pub calls: &'static str,
    pub show_content: &'static str,
    pub friends_online: &'static str,
    pub privacy: &'static str,
    pub sounds: &'static str,
    pub ringtone: &'static str,
    pub activity: &'static str,
    pub volume: &'static str,
    pub preview_participant: &'static str,
    pub preview_ringtone: &'static str,
    pub save: &'static str,
    pub saving: &'static str,
    pub saved: &'static str,
    pub save_failed: &'static str,
    pub preview_failed: &'static str,
    pub generic: fn(Kind) -> &'static str,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::main_window) enum Setting {
    Desktop,
    Messages,
    Mentions,
    Calls,
    Content,
    FriendsOnline,
    Ringtone,
    Activity,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::main_window) enum Message {
    Toggle(Setting, bool),
    SetVolume(u16),
    Preview(Sound),
    Save,
}

pub(super) struct Panel {
    saved: Preferences,
    draft: Preferences,
    saving: bool,
    feedback: Option<Event>,
}

impl Panel {
    pub(super) fn new(preferences: Preferences) -> Self {
        Self {
            saved: preferences,
            draft: preferences,
            saving: false,
            feedback: None,
        }
    }

    pub(super) fn preferences(&self) -> Preferences {
        self.saved
    }

    pub(super) fn is_saving(&self) -> bool {
        self.saving
    }

    pub(super) fn reset(&mut self) {
        if !self.saving {
            self.draft = self.saved;
            self.feedback = None;
        }
    }

    pub(super) fn apply(&mut self, event: Event) {
        match event {
            Event::Saved(preferences) => {
                self.saving = false;
                self.saved = preferences;
                self.draft = preferences;
            }
            Event::SaveFailed => self.saving = false,
            Event::PreviewFailed => {}
        }
        self.feedback = Some(event);
    }

    pub(super) fn update(&mut self, workspace: &mut impl Workspace, message: Message) {
        if self.saving {
            return;
        }
        self.feedback = None;
        match message {
            Message::Toggle(Setting::Desktop, enabled) => self.draft.desktop.enabled = enabled,
            Message::Toggle(Setting::Messages, enabled) => self.draft.desktop.messages = enabled,
            Message::Toggle(Setting::Mentions, enabled) => {
                self.draft.desktop.mentions_only = enabled
            }
            Message::Toggle(Setting::Calls, enabled) => self.draft.desktop.calls = enabled,
            Message::Toggle(Setting::Content, enabled) => self.draft.desktop.show_content = enabled,
            Message::Toggle(Setting::FriendsOnline, enabled) => {
                self.draft.desktop.friends_online = enabled
            }
            Message::Toggle(Setting::Ringtone, enabled) => self.draft.sounds.ringtone = enabled,
            Message::Toggle(Setting::Activity, enabled) => {
                self.draft.sounds.participant_activity = enabled
            }
            Message::SetVolume(percent) => self.draft.sounds.volume_percent = percent,
            Message::Preview(sound) => {
                if workspace
                    .request_notifications(Request::Preview {
                        sound,
                        volume_percent: self.draft.sounds.volume_percent,
                    })
                    .is_err()
                {
                    self.feedback = Some(Event::PreviewFailed);
                }
            }
            Message::Save if self.draft != self.saved => {
                self.saving = workspace
                    .request_notifications(Request::Save(self.draft))
                    .is_ok();
                if !self.saving {
                    self.feedback = Some(Event::SaveFailed);
                }
            }
            Message::Save => {}
        }
    }

    pub(super) fn view(&self, copy: NotificationCopy) -> Element<'_, Message> {
        let desktop = self.draft.desktop;
        let sounds = self.draft.sounds;
        let enabled = !self.saving;
        let desktop_enabled = enabled && desktop.enabled;
        let toggle = |label, value, setting, editable: bool| {
            let control = checkbox(value)
                .style(appearance::fields::checkbox)
                .label(label);
            if editable {
                control.on_toggle(move |value| Message::Toggle(setting, value))
            } else {
                control
            }
        };
        let body = column![
            toggle(
                copy.show_desktop,
                desktop.enabled,
                Setting::Desktop,
                enabled
            ),
            toggle(
                copy.messages,
                desktop.messages,
                Setting::Messages,
                desktop_enabled
            ),
            toggle(
                copy.mentions_only,
                desktop.mentions_only,
                Setting::Mentions,
                desktop_enabled && desktop.messages
            ),
            toggle(copy.calls, desktop.calls, Setting::Calls, desktop_enabled),
            toggle(
                copy.show_content,
                desktop.show_content,
                Setting::Content,
                desktop_enabled
            ),
            text(copy.privacy).size(13).color(appearance::MUTED),
            toggle(
                copy.friends_online,
                desktop.friends_online,
                Setting::FriendsOnline,
                enabled
            ),
            rule::horizontal(1).style(appearance::rule_style),
            text(copy.sounds).size(17),
            row![
                container(toggle(
                    copy.ringtone,
                    sounds.ringtone,
                    Setting::Ringtone,
                    enabled
                ))
                .width(Length::Fill),
                button(text(copy.preview_ringtone).size(13))
                    .style(appearance::quiet)
                    .on_press_maybe(
                        (enabled && sounds.volume_percent != 0)
                            .then_some(Message::Preview(Sound::Ringtone))
                    ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            row![
                container(toggle(
                    copy.activity,
                    sounds.participant_activity,
                    Setting::Activity,
                    enabled,
                ))
                .width(Length::Fill),
                button(text(copy.preview_participant).size(13))
                    .style(appearance::quiet)
                    .on_press_maybe(
                        (enabled && sounds.volume_percent != 0)
                            .then_some(Message::Preview(Sound::Participant))
                    ),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
            row![
                text(copy.volume).width(Length::Fill),
                text(format!("{}%", sounds.volume_percent)).color(appearance::MUTED),
            ]
            .align_y(Alignment::Center),
            slider(0..=100, sounds.volume_percent, Message::SetVolume)
                .style(appearance::fields::slider),
        ]
        .spacing(12)
        .width(Length::Fill);
        let feedback = if self.saving {
            copy.saving
        } else if let Some(feedback) = self.feedback {
            match feedback {
                Event::Saved(_) => copy.saved,
                Event::SaveFailed => copy.save_failed,
                Event::PreviewFailed => copy.preview_failed,
            }
        } else {
            ""
        };
        column![
            container(text(copy.title).size(21)).padding([16, 20]),
            scrollable(container(body).padding([0, 20]))
                .style(appearance::fields::scrollable)
                .height(Length::Fill),
            rule::horizontal(1).style(appearance::rule_style),
            container(
                row![
                    text(feedback).size(13).width(Length::Fill),
                    button(if self.saving { copy.saving } else { copy.save })
                        .style(appearance::accent)
                        .padding([8, 14])
                        .on_press_maybe(
                            (enabled && self.draft != self.saved).then_some(Message::Save)
                        ),
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([12, 20]),
        ]
        .height(Length::Fill)
        .into()
    }
}
