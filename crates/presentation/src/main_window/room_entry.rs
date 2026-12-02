//! Room-entry dialog state and messages. The shell executes room requests.

use super::{RoomStatusCopy, Status, appearance};
use campfire_application::room::RoomRequest;
use iced::{
    Element, Length, Task, Theme,
    keyboard::{Key, key::Named},
    widget::{Id, button, column, container, row, space, text, text_editor, text_input},
};

const FIELD_ID: &str = "room-entry-field";

#[derive(Clone, Copy)]
pub struct RoomEntryCopy {
    pub add_room: &'static str,
    pub create_tab: &'static str,
    pub join_tab: &'static str,
    pub room_name: &'static str,
    pub room_name_example: &'static str,
    pub create_room_hint: &'static str,
    pub invitation_label: &'static str,
    pub invite: &'static str,
    pub create: &'static str,
    pub join: &'static str,
    pub cancel: &'static str,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Create,
    Join,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Open,
    Select(Tab),
    Title(String),
    Invitation(text_editor::Action),
    Submit,
    Cancel,
}

pub(super) enum Effect {
    Focus,
    OpenRoom(RoomRequest),
    CancelOpening,
}

#[derive(Default)]
pub(super) struct Dialog {
    open: bool,
    tab: Tab,
    title: String,
    invitation: text_editor::Content,
    has_invitation: bool,
    error: Option<Status>,
}

impl Dialog {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn dismiss(&mut self) {
        self.open = false;
        self.error = None;
    }

    pub(super) fn show_error(&mut self, error: Status) {
        self.error = Some(error);
    }

    pub(super) fn set_copy(&mut self, copy: RoomStatusCopy) {
        self.error = self.error.take().and_then(|status| status.translate(copy));
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        available: bool,
        opening: bool,
    ) -> Option<Effect> {
        match message {
            Message::Open if available && !self.open => {
                self.open = true;
                Some(Effect::Focus)
            }
            Message::Cancel if self.open && opening => Some(Effect::CancelOpening),
            Message::Cancel if self.open => {
                self.dismiss();
                None
            }
            _ if !self.open || !available => None,
            Message::Select(tab) if tab != self.tab => {
                self.tab = tab;
                self.error = None;
                Some(Effect::Focus)
            }
            Message::Title(title) if self.tab == Tab::Create => {
                self.title = title;
                self.error = None;
                None
            }
            Message::Invitation(action) if self.tab == Tab::Join => {
                let edited = action.is_edit();
                self.invitation.perform(action);
                if edited {
                    self.has_invitation = self
                        .invitation
                        .lines()
                        .any(|line| !line.text.trim().is_empty());
                    self.error = None;
                }
                None
            }
            Message::Submit if self.can_submit() => Some(Effect::OpenRoom(match self.tab {
                Tab::Create => RoomRequest::Create(self.title.clone()),
                Tab::Join => RoomRequest::Join(self.invitation.text()),
            })),
            _ => None,
        }
    }

    fn can_submit(&self) -> bool {
        match self.tab {
            Tab::Create => !self.title.trim().is_empty(),
            Tab::Join => self.has_invitation,
        }
    }

    pub(super) fn view<'a>(
        &'a self,
        copy: RoomEntryCopy,
        opening: Option<&'a str>,
    ) -> Element<'a, Message> {
        let editing = opening.is_none();
        let tabs = [(Tab::Create, copy.create_tab), (Tab::Join, copy.join_tab)]
            .into_iter()
            .fold(row![].spacing(3), |tabs, (tab, label)| {
                let selected = self.tab == tab;
                tabs.push(
                    button(text(label).size(15).wrapping(text::Wrapping::None))
                        .style(if selected {
                            appearance::selected_tab
                        } else {
                            appearance::muted
                        })
                        .padding([7, 14])
                        .height(34)
                        .on_press_maybe((editing && !selected).then_some(Message::Select(tab))),
                )
            });
        let submit = (editing && self.can_submit()).then_some(Message::Submit);
        let (fields, submit_label): (Element<'_, Message>, _) = match self.tab {
            Tab::Create => (
                column![
                    text(copy.room_name),
                    text_input(copy.room_name_example, &self.title)
                        .style(appearance::fields::text_input)
                        .id(Id::new(FIELD_ID))
                        .padding(10)
                        .on_input_maybe(editing.then_some(Message::Title))
                        .on_submit_maybe(submit.clone()),
                    text(copy.create_room_hint).size(14),
                ]
                .spacing(8)
                .into(),
                copy.create,
            ),
            Tab::Join => {
                let field = text_editor(&self.invitation)
                    .style(appearance::fields::text_editor)
                    .id(Id::new(FIELD_ID))
                    .placeholder(copy.invite)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .height(86)
                    .padding(10)
                    .key_binding(|press| {
                        if matches!(press.status, text_editor::Status::Focused { .. })
                            && press.key == Key::Named(Named::Enter)
                            && press.modifiers.command()
                        {
                            return Some(text_editor::Binding::Custom(Message::Submit));
                        }
                        text_editor::Binding::from_key_press(press)
                    });
                let field = if editing {
                    field.on_action(Message::Invitation)
                } else {
                    field
                };
                (
                    column![text(copy.invitation_label), field]
                        .spacing(8)
                        .into(),
                    copy.join,
                )
            }
        };
        let tabs = container(tabs)
            .padding(3)
            .style(|theme| appearance::rounded(appearance::input(theme), 10.0));
        let header = row![
            text(copy.add_room).size(21).width(Length::Fill),
            appearance::icon_button(
                appearance::Icon::Close,
                appearance::MUTED,
                copy.cancel,
                Some(Message::Cancel),
            ),
        ]
        .spacing(8)
        .align_y(iced::Alignment::Center);
        let mut content = column![header, tabs, fields].spacing(16);
        if let Some(opening) = opening {
            content = content.push(text(opening));
        }
        if let Some(error) = self.error.as_ref().map(Status::text) {
            content = content.push(text(error).style(|theme: &Theme| text::Style {
                color: Some(theme.palette().danger),
            }));
        }
        container(
            content.push(
                row![
                    space::horizontal(),
                    button(copy.cancel)
                        .style(appearance::quiet)
                        .on_press(Message::Cancel),
                    button(submit_label)
                        .style(appearance::accent)
                        .on_press_maybe(submit),
                ]
                .spacing(8),
            ),
        )
        .width(Length::Fill)
        .max_width(504)
        .padding(20)
        .style(appearance::dialog)
        .into()
    }
}

pub(super) fn focus<ParentMessage: 'static>() -> Task<ParentMessage> {
    iced::widget::operation::focus(Id::new(FIELD_ID))
}
