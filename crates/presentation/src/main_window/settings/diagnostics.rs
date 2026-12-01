//! Export and reveal the active session's anonymous report.

use crate::{localization::tr, main_window::appearance};
use campfire_application::{
    diagnostics::{Error, Workspace},
    session::QueueUnavailable,
};
use iced::{
    Alignment, Element, Length, Task,
    widget::{button, column, container, row, scrollable, text},
};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub(in crate::main_window) enum Message {
    Save,
    Saved(Result<PathBuf, Error>),
    Reveal,
    Revealed(Result<(), Error>),
}

impl Message {
    pub(super) fn is_completion(&self) -> bool {
        matches!(self, Self::Saved(_) | Self::Revealed(_))
    }
}

#[derive(Default)]
pub(super) struct Panel {
    report: Option<PathBuf>,
    state: State,
}

#[derive(Default, PartialEq, Eq)]
enum State {
    #[default]
    Idle,
    Saving,
    Revealing,
    Busy,
    SaveFailed,
    RevealFailed,
}

impl Panel {
    pub(super) fn is_saving(&self) -> bool {
        self.state == State::Saving
    }

    fn busy(&self) -> bool {
        matches!(self.state, State::Saving | State::Revealing)
    }

    pub(super) fn update(
        &mut self,
        workspace: &mut impl Workspace,
        message: Message,
        loaded_messages_count: usize,
    ) -> Task<Message> {
        match message {
            Message::Save if !self.busy() => {
                self.state = State::Saving;
                return Task::perform(
                    workspace.export_diagnostics(loaded_messages_count),
                    Message::Saved,
                );
            }
            Message::Saved(result) if self.state == State::Saving => {
                self.state = match result {
                    Ok(path) => {
                        self.report = Some(path);
                        State::Idle
                    }
                    Err(Error::Busy | Error::Queue(QueueUnavailable::Full)) => State::Busy,
                    Err(_) => State::SaveFailed,
                };
            }
            Message::Reveal if !self.busy() && self.report.is_some() => {
                self.state = State::Revealing;
                return Task::perform(workspace.reveal_diagnostics(), Message::Revealed);
            }
            Message::Revealed(result) if self.state == State::Revealing => {
                self.state = match result {
                    Ok(()) => State::Idle,
                    Err(Error::Busy | Error::Queue(QueueUnavailable::Full)) => State::Busy,
                    Err(_) => State::RevealFailed,
                };
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn view(&self) -> Element<'_, Message> {
        let mut actions = row![
            button(tr!(save_report))
                .style(appearance::accent)
                .on_press_maybe((!self.busy()).then_some(Message::Save))
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if self.report.is_some() {
            actions = actions.push(
                button(tr!(show_report_in_folder))
                    .style(appearance::quiet)
                    .on_press_maybe((!self.busy()).then_some(Message::Reveal)),
            );
        }
        let mut content = column![
            text(tr!(diagnostics)).size(21),
            text(tr!(app_version_media_settings_and_current_session_counters)),
            actions.wrap(),
        ]
        .spacing(12);
        content = match self.state {
            State::Saving => content.push(text(tr!(iced_diagnostics_saving))),
            State::Busy => content.push(text(tr!(iced_diagnostics_busy))),
            State::SaveFailed => {
                content.push(text(tr!(iced_diagnostics_save_failed)).color(appearance::DANGER))
            }
            State::RevealFailed => {
                content.push(text(tr!(iced_file_reveal_failed)).color(appearance::DANGER))
            }
            State::Idle | State::Revealing => {
                if let Some(path) = self.report.as_ref() {
                    content = content
                        .push(text(tr!(diagnostics_saved)))
                        .push(text(path.to_string_lossy()).wrapping(text::Wrapping::WordOrGlyph));
                }
                content
            }
        };
        scrollable(container(content).padding(20).width(Length::Fill))
            .style(appearance::fields::scrollable)
            .height(Length::Fill)
            .into()
    }
}
