//! Local avatar preview, picker actions and persistence feedback.

use super::super::appearance;
use campfire_application::profile::{
    Avatar,
    avatar_settings::{Error, Request, Update, Workspace},
};
use iced::{
    Alignment, Element,
    widget::{button, column, row, text},
};

/// Localized controls and feedback of the avatar editor.
#[derive(Clone, Copy)]
pub struct AvatarCopy {
    pub title: &'static str,
    pub choose: &'static str,
    pub remove: &'static str,
    pub open_picker_failed: &'static str,
    pub read_image_failed: &'static str,
    pub interrupted: &'static str,
    pub save_failed: &'static str,
    pub backup_warning: &'static str,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::main_window) enum Message {
    Choose,
    Remove,
}

#[derive(Default)]
enum State {
    #[default]
    Ready,
    Pending,
    Failed(Error),
    BackupWarning,
}

#[derive(Default)]
pub(super) struct Panel {
    state: State,
}

impl Panel {
    pub(super) fn is_busy(&self) -> bool {
        matches!(self.state, State::Pending)
    }

    pub(super) fn update(&mut self, workspace: &mut impl Workspace, message: Message) {
        if self.is_busy() {
            return;
        }
        let request = match message {
            Message::Choose => Request::ChooseImage,
            Message::Remove => Request::Remove,
        };
        self.state = if workspace.request_avatar(request).is_ok() {
            State::Pending
        } else {
            State::Failed(match request {
                Request::ChooseImage => Error::OpenPicker,
                Request::Remove => Error::Persist,
            })
        };
    }

    /// An outer `None` means no change and an inner `None` means removal.
    pub(super) fn poll(&mut self, workspace: &mut impl Workspace) -> Option<Option<Avatar>> {
        match workspace.poll_avatar()? {
            Ok(Update::Changed {
                avatar,
                backup_warning,
            }) => {
                self.state = if backup_warning {
                    State::BackupWarning
                } else {
                    State::Ready
                };
                Some(avatar)
            }
            Ok(Update::Unchanged) => {
                self.state = State::Ready;
                None
            }
            Err(error) => {
                self.state = State::Failed(error);
                None
            }
        }
    }

    pub(super) fn view(
        &self,
        name: &str,
        avatar: Option<&appearance::DisplayAvatar>,
        copy: AvatarCopy,
    ) -> Element<'static, Message> {
        let editable = !self.is_busy();
        let mut controls = row![
            button(text(copy.choose))
                .style(appearance::quiet)
                .on_press_maybe(editable.then_some(Message::Choose))
        ]
        .spacing(6);
        if avatar.is_some() {
            controls = controls.push(
                button(text(copy.remove))
                    .style(appearance::danger)
                    .on_press_maybe(editable.then_some(Message::Remove)),
            );
        }

        let mut panel = column![
            text(copy.title).size(16),
            row![
                appearance::avatar(name, name, avatar, 52.0),
                controls.wrap()
            ]
            .align_y(Alignment::Center)
            .spacing(10),
        ]
        .spacing(8);
        if let State::Failed(error) = self.state {
            let label = match error {
                Error::OpenPicker => copy.open_picker_failed,
                Error::Interrupted => copy.interrupted,
                Error::InvalidImage => copy.read_image_failed,
                Error::Persist | Error::WorkspaceClosed => copy.save_failed,
            };
            panel = panel.push(text(label).color(appearance::DANGER));
        } else if matches!(self.state, State::BackupWarning) {
            panel = panel.push(text(copy.backup_warning).color(appearance::MUTED));
        }
        panel.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use campfire_application::session::QueueUnavailable;

    #[derive(Default)]
    struct FakeWorkspace {
        request: Option<Request>,
        outcome: Option<Result<Update, Error>>,
    }

    impl Workspace for FakeWorkspace {
        fn request_avatar(&mut self, request: Request) -> Result<(), QueueUnavailable> {
            self.request = Some(request);
            Ok(())
        }

        fn poll_avatar(&mut self) -> Option<Result<Update, Error>> {
            self.outcome.take()
        }
    }

    #[test]
    fn cancelling_an_image_picker_preserves_the_current_avatar() {
        let mut workspace = FakeWorkspace::default();
        let mut panel = Panel::default();

        panel.update(&mut workspace, Message::Choose);
        panel.update(&mut workspace, Message::Remove);
        assert_eq!(workspace.request, Some(Request::ChooseImage));
        workspace.outcome = Some(Ok(Update::Unchanged));
        assert!(panel.poll(&mut workspace).is_none());
        assert!(!panel.is_busy());

        panel.update(&mut workspace, Message::Remove);
        assert_eq!(workspace.request, Some(Request::Remove));
        workspace.outcome = Some(Ok(Update::Changed {
            avatar: None,
            backup_warning: false,
        }));
        assert_eq!(panel.poll(&mut workspace), Some(None));
    }
}
