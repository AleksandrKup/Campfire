//! Reaction picker and counters for a message in the active room.

use campfire_application::{
    chat::{
        room_actions::MessageTarget,
        room_reactions::{ReactionEmoji, ReactionError, ReactionRequest},
    },
    room::{RoomMessage, RoomWorkspace},
};
use iced::{
    Element,
    widget::{button, column, row, text},
};

#[derive(Clone, Copy)]
pub struct ReactionCopy {
    pub add: &'static str,
    pub labels: [&'static str; ReactionEmoji::ALL.len()],
    pub error: fn(ReactionError) -> &'static str,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Open(MessageTarget),
    Set(ReactionRequest),
}

#[derive(Default)]
pub(super) struct Controls {
    picker: Option<MessageTarget>,
    pending: bool,
    error: Option<ReactionError>,
    unavailable: bool,
}

impl Controls {
    pub(super) fn is_busy(&self) -> bool {
        self.pending
    }

    pub(super) fn update(&mut self, message: Message, workspace: &mut impl RoomWorkspace) {
        if self.is_busy() || self.unavailable {
            return;
        }
        match message {
            Message::Open(target) if self.picker.as_ref() == Some(&target) => {
                self.picker = None;
            }
            Message::Open(target) => self.picker = Some(target),
            Message::Set(request) => {
                self.picker = None;
                self.error = None;
                match workspace.react(request) {
                    Ok(()) => self.pending = true,
                    Err(error) => self.failed(error, true),
                }
            }
        }
    }

    pub(super) fn finished(&mut self, local: bool) {
        if local {
            self.pending = false;
        }
    }

    pub(super) fn failed(&mut self, error: ReactionError, local: bool) {
        self.finished(local);
        self.unavailable |= error == ReactionError::HistoryUnavailable;
        self.error = Some(error);
    }

    pub(super) fn error(&self) -> Option<ReactionError> {
        self.error
    }

    pub(super) fn view<'a>(
        &self,
        message: &'a RoomMessage,
        copy: ReactionCopy,
        enabled: bool,
    ) -> Element<'a, Message> {
        if message.deleted {
            return row![].into();
        }
        let enabled = enabled && !self.is_busy() && !self.unavailable;
        let mut counters = row![].spacing(6);
        for reaction in &message.reactions {
            let emoji = reaction.emoji;
            counters = counters.push(reaction_button(
                message,
                emoji,
                reaction.own,
                format!("{} {}", emoji.symbol(), reaction.count),
                enabled,
            ));
        }
        let mut picker_button = button(copy.add).style(button::secondary).padding([3, 7]);
        if enabled {
            picker_button = picker_button.on_press_with(move || Message::Open(message.into()));
        }
        let counters = counters.push(picker_button).wrap();
        if self
            .picker
            .as_ref()
            .is_some_and(|target| target.matches(message))
        {
            let mut picker = row![].spacing(6);
            for (emoji, label) in ReactionEmoji::ALL.into_iter().zip(copy.labels) {
                let own = message
                    .reactions
                    .iter()
                    .any(|reaction| reaction.emoji == emoji && reaction.own);
                picker = picker.push(reaction_button(message, emoji, own, label, enabled));
            }
            column![counters, picker.wrap()].spacing(4).into()
        } else {
            counters.into()
        }
    }
}

fn reaction_button<'a>(
    message: &'a RoomMessage,
    emoji: ReactionEmoji,
    own: bool,
    label: impl iced::widget::text::IntoFragment<'a>,
    enabled: bool,
) -> Element<'a, Message> {
    let mut control = button(text(label))
        .style(if own {
            button::primary
        } else {
            button::secondary
        })
        .padding([3, 7]);
    if enabled {
        control = control.on_press_with(move || {
            Message::Set(ReactionRequest {
                target: message.into(),
                emoji,
                enabled: !own,
            })
        });
    }
    control.into()
}
