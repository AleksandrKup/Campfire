//! Reaction picker and counters for a message in the active room.

use super::{appearance, contacts};
use campfire_application::{
    chat::room_reactions::{ReactionEmoji, ReactionError, ReactionRequest},
    contacts::RoomParticipant,
    room::{RoomMessage, RoomWorkspace},
};
use iced::{
    Alignment, Element, Font,
    widget::{button, container, row, text, tooltip},
};
use std::collections::HashMap;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub struct ReactionCopy {
    pub labels: [&'static str; ReactionEmoji::ALL.len()],
    pub error: fn(ReactionError) -> &'static str,
}

#[derive(Clone, Debug)]
pub(super) enum Message {
    Set(ReactionRequest),
}

#[derive(Default)]
pub(super) struct Controls {
    pending: bool,
    error: Option<ReactionError>,
    unavailable: bool,
    known_authors: HashMap<String, AuthorName>,
}

struct AuthorName {
    name: String,
    /// Live room names take priority over historical message names.
    message_timestamp: Option<u64>,
}

impl Controls {
    pub(super) fn remember_members(&mut self, members: &[RoomParticipant]) {
        for member in members {
            if !member.name.trim().is_empty() {
                self.known_authors.insert(
                    member.id.clone(),
                    AuthorName {
                        name: member.name.clone(),
                        message_timestamp: None,
                    },
                );
            }
        }
    }

    pub(super) fn remember_message(&mut self, message: &RoomMessage) {
        if message.author.trim().is_empty()
            || self
                .known_authors
                .get(&message.author_id)
                .is_some_and(|known| {
                    known
                        .message_timestamp
                        .is_none_or(|timestamp| timestamp >= message.timestamp)
                })
        {
            return;
        }
        self.known_authors.insert(
            message.author_id.clone(),
            AuthorName {
                name: message.author.clone(),
                message_timestamp: Some(message.timestamp),
            },
        );
    }

    fn author_name<'a>(
        &'a self,
        author: &str,
        members: &'a [RoomParticipant],
        contacts: &'a contacts::Panel,
    ) -> &'a str {
        members
            .iter()
            .find(|member| member.id == author && !member.name.trim().is_empty())
            .map(|member| member.name.as_str())
            .or_else(|| {
                contacts
                    .friend_by_peer(author)
                    .filter(|friend| !friend.name.trim().is_empty())
                    .map(|friend| friend.name.as_str())
            })
            .or_else(|| {
                self.known_authors
                    .get(author)
                    .map(|known| known.name.as_str())
            })
            .unwrap_or_else(|| crate::localization::tr!(member))
    }

    pub(super) fn is_busy(&self) -> bool {
        self.pending
    }

    pub(super) fn update(&mut self, message: Message, workspace: &mut impl RoomWorkspace) {
        if self.is_busy() || self.unavailable {
            return;
        }
        match message {
            Message::Set(request) => {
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
        enabled: bool,
        members: &[RoomParticipant],
        contacts: &contacts::Panel,
    ) -> Option<Element<'a, Message>> {
        if message.deleted {
            return None;
        }
        let enabled = enabled && !self.is_busy() && !self.unavailable;
        if message.reactions.is_empty() {
            return None;
        }
        let mut counters = row![].spacing(6);
        for reaction in &message.reactions {
            let emoji = reaction.emoji;
            let authors = reaction
                .actors
                .iter()
                .map(|author| self.author_name(author, members, contacts))
                .collect::<Vec<_>>()
                .join(", ");
            counters = counters.push(
                tooltip(
                    reaction_button(
                        message,
                        emoji,
                        reaction.own,
                        Some(reaction.count),
                        13,
                        enabled,
                    ),
                    container(text(authors).size(13).wrapping(text::Wrapping::WordOrGlyph))
                        .max_width(280),
                    tooltip::Position::Top,
                )
                .padding(8)
                .gap(4)
                .style(|theme| appearance::card(theme, 8.0)),
            );
        }
        Some(counters.wrap().into())
    }

    pub(super) fn menu_buttons<'a>(
        &self,
        message: &'a RoomMessage,
        copy: ReactionCopy,
        enabled: bool,
    ) -> Element<'a, Message> {
        let enabled = enabled && !self.is_busy() && !self.unavailable;
        let controls = ReactionEmoji::ALL
            .into_iter()
            .zip(copy.labels)
            .map(|(emoji, label)| {
                let own = message
                    .reactions
                    .iter()
                    .any(|reaction| reaction.emoji == emoji && reaction.own);
                tooltip(
                    reaction_button(message, emoji, own, None, 18, enabled),
                    text(label).size(12),
                    tooltip::Position::Top,
                )
                .into()
            });
        row(controls).spacing(3).wrap().into()
    }
}

fn reaction_button<'a>(
    message: &'a RoomMessage,
    emoji: ReactionEmoji,
    own: bool,
    count: Option<usize>,
    text_size: u32,
    enabled: bool,
) -> Element<'a, Message> {
    // Keep an installed text face from intercepting monochrome heart/smiley glyphs.
    // This font is local to the emoji; reaction counts retain the normal UI font.
    let emoji_font = if cfg!(target_os = "windows") {
        Font::with_name("Segoe UI Emoji")
    } else {
        Font::with_name("Noto Color Emoji")
    };
    let symbol = if emoji == ReactionEmoji::Heart {
        "\u{2764}\u{fe0f}"
    } else {
        emoji.symbol()
    };
    let mut label = row![
        text(symbol)
            .size(text_size)
            .font(emoji_font)
            .shaping(text::Shaping::Advanced)
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    if let Some(count) = count {
        label = label.push(text(count.to_string()).size(text_size));
    }
    let mut control = button(label)
        .style(if own {
            appearance::selected
        } else {
            appearance::muted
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
