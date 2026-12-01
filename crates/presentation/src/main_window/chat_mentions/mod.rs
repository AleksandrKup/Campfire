//! The participant picker and its single draft insertion effect.

mod input;

use super::appearance;
use crate::localization::tr;
use campfire_application::{
    chat::mentions::{self, InsertError},
    contacts::RoomParticipant,
    session::SessionId,
};
use iced::{
    Alignment, Element, Length, Subscription, Task, keyboard,
    widget::{Id, button, column, container, row, scrollable, text, text_input, tooltip},
    window,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub(super) const COMPOSER_ID: &str = "room-composer";
const QUERY_ID: &str = "room-mention-query";
const RESULTS_ID: &str = "room-mention-results";
const RESULT_HEIGHT: f32 = 34.0;
const RESULT_GAP: f32 = 3.0;
const RESULT_VIEWPORT: f32 = 224.0;

#[derive(Clone, Debug)]
pub(super) enum Message {
    Toggle,
    Captured(SessionId, Option<Range<usize>>),
    Search(String),
    Navigate(window::Id, bool),
    Choose(String),
    Close,
}

#[derive(Default)]
pub(super) struct Panel(Option<Picker>);

struct Picker {
    ticket: SessionId,
    selection: Option<Range<usize>>,
    query: String,
    selected: usize,
    too_long: bool,
}

impl Panel {
    pub(super) fn close(&mut self) -> bool {
        self.0.take().is_some()
    }

    pub(super) fn is_open(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn update(
        &mut self,
        message: Message,
        draft: &str,
        members: &[RoomParticipant],
    ) -> (Task<Message>, Option<String>) {
        match message {
            Message::Toggle => {
                if self.close() {
                    return (iced::widget::operation::focus(Id::new(COMPOSER_ID)), None);
                }
                let ticket = SessionId::unique();
                self.0 = Some(Picker {
                    ticket,
                    selection: None,
                    query: String::new(),
                    selected: 0,
                    too_long: false,
                });
                return (
                    input::selection(draft).map(move |range| Message::Captured(ticket, range)),
                    None,
                );
            }
            Message::Captured(ticket, range) => {
                if let Some(picker) = self.0.as_mut().filter(|picker| picker.ticket == ticket) {
                    if let Some(selection) = range.and_then(|range| byte_range(draft, range)) {
                        picker.selection = Some(selection);
                        return (iced::widget::operation::focus(Id::new(QUERY_ID)), None);
                    }
                    self.close();
                }
            }
            Message::Search(mut query) => {
                if let Some(picker) = &mut self.0 {
                    if let Some((end, _)) = query.char_indices().nth(80) {
                        query.truncate(end);
                    }
                    picker.query = query;
                    picker.selected = 0;
                    picker.too_long = false;
                    return (
                        iced::widget::operation::snap_to(
                            Id::new(RESULTS_ID),
                            iced::widget::operation::RelativeOffset::START,
                        ),
                        None,
                    );
                }
            }
            Message::Navigate(_, up) => {
                if let Some(picker) = &mut self.0 {
                    let limit = matching(members, &picker.query).len().saturating_sub(1);
                    picker.selected = if up {
                        picker.selected.saturating_sub(1)
                    } else {
                        picker.selected + 1
                    }
                    .min(limit);
                    let center =
                        picker.selected as f32 * (RESULT_HEIGHT + RESULT_GAP) + RESULT_HEIGHT / 2.0;
                    return (
                        iced::widget::operation::scroll_to(
                            Id::new(RESULTS_ID),
                            iced::widget::operation::AbsoluteOffset {
                                x: 0.0,
                                y: (center - RESULT_VIEWPORT / 2.0).max(0.0),
                            },
                        ),
                        None,
                    );
                }
            }
            Message::Choose(identity) => {
                if let Some(picker) = &mut self.0
                    && let Some(selection) = picker.selection.clone()
                    && members.iter().any(|member| member.id == identity)
                {
                    let mut edited = draft.to_owned();
                    match mentions::insert(&mut edited, selection, &identity) {
                        Ok(cursor_byte) => {
                            let cursor = edited
                                .grapheme_indices(true)
                                .take_while(|(offset, _)| *offset < cursor_byte)
                                .count();
                            self.close();
                            let focus = iced::widget::operation::focus(Id::new(COMPOSER_ID)).chain(
                                iced::widget::operation::move_cursor_to(
                                    Id::new(COMPOSER_ID),
                                    cursor,
                                ),
                            );
                            return (focus, Some(edited));
                        }
                        Err(InsertError::MessageTooLong) => picker.too_long = true,
                        Err(_) => {
                            self.close();
                        }
                    }
                }
            }
            Message::Close if self.close() => {
                return (iced::widget::operation::focus(Id::new(COMPOSER_ID)), None);
            }
            Message::Close => {}
        }
        (Task::none(), None)
    }

    pub(super) fn view<'a>(
        &'a self,
        members: &'a [RoomParticipant],
    ) -> Option<Element<'a, Message>> {
        let picker = self.0.as_ref()?;
        picker.selection.as_ref()?;
        let candidates = matching(members, &picker.query);
        let selected = picker.selected.min(candidates.len().saturating_sub(1));
        let chosen = candidates
            .get(selected)
            .map(|(_, member)| Message::Choose(member.id.clone()));
        let mut results = column![].spacing(RESULT_GAP);
        if candidates.is_empty() {
            results = results.push(text(tr!(no_matching_members)).color(appearance::MUTED));
        }
        for (index, (_, member)) in candidates.into_iter().enumerate() {
            results = results.push(
                tooltip(
                    button(text(format!("{} · {}", member.name, &member.id[..8])))
                        .style(if index == selected {
                            appearance::selected_tab
                        } else {
                            appearance::quiet
                        })
                        .width(Length::Fill)
                        .height(RESULT_HEIGHT)
                        .on_press_with(|| Message::Choose(member.id.clone())),
                    text(&member.id).size(12),
                    tooltip::Position::Top,
                )
                .style(|theme| appearance::card(theme, 6.0)),
            );
        }
        let mut content = column![
            row![
                text(tr!(mention_a_member)).width(Length::Fill),
                appearance::icon_button(
                    appearance::Icon::Close,
                    appearance::MUTED,
                    tr!(close),
                    Some(Message::Close)
                ),
            ]
            .align_y(Alignment::Center),
            text_input(tr!(name_or_public_key), &picker.query)
                .id(Id::new(QUERY_ID))
                .style(appearance::fields::text_input)
                .on_input(Message::Search)
                .on_submit_maybe(chosen),
            container(
                scrollable(results)
                    .style(appearance::fields::scrollable)
                    .id(Id::new(RESULTS_ID))
            )
            .max_height(RESULT_VIEWPORT),
            text(tr!(keys_distinguish_members_with_the_same_name_selecting_a))
                .size(12)
                .color(appearance::MUTED),
        ]
        .spacing(7);
        if picker.too_long {
            content = content.push(text(tr!(message_too_long_shorten_it_or_send_it_as)).size(13));
        }
        Some(
            container(content)
                .padding(12)
                .width(360)
                .style(|theme| appearance::card(theme, 8.0))
                .into(),
        )
    }
}

pub(super) fn shortcuts() -> Subscription<Message> {
    iced::event::listen_with(|event, _, id| {
        let iced::Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) = event else {
            return None;
        };
        match key {
            keyboard::Key::Named(keyboard::key::Named::ArrowUp) => {
                Some(Message::Navigate(id, true))
            }
            keyboard::Key::Named(keyboard::key::Named::ArrowDown) => {
                Some(Message::Navigate(id, false))
            }
            _ => None,
        }
    })
}

fn matching<'a>(members: &'a [RoomParticipant], query: &str) -> Vec<(String, &'a RoomParticipant)> {
    let query = query.trim().to_lowercase();
    let mut candidates: Vec<_> = members
        .iter()
        .filter(|member| mentions::valid_identity(&member.id))
        .filter_map(|member| {
            let name = member.name.to_lowercase();
            (name.contains(&query) || member.id.contains(&query)).then_some((name, member))
        })
        .collect();
    candidates.sort_unstable_by(|(name, member), (other, peer)| {
        name.cmp(other).then_with(|| member.id.cmp(&peer.id))
    });
    candidates
}

pub(super) fn composer_input<'a>(
    input: text_input::TextInput<'a, super::Message>,
) -> Element<'a, super::Message> {
    self::input::view(input)
}

fn byte_range(text: &str, graphemes: Range<usize>) -> Option<Range<usize>> {
    let mut boundaries = text
        .grapheme_indices(true)
        .map(|(offset, _)| offset)
        .chain(std::iter::once(text.len()));
    let start = boundaries.nth(graphemes.start)?;
    let end = if graphemes.is_empty() {
        start
    } else {
        boundaries.nth(graphemes.len() - 1)?
    };
    Some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iced_cursor_selection_uses_complete_graphemes() {
        let draft = "я👩‍💻е\u{301} конец";
        let start = "я".len();
        let end = "я👩‍💻е\u{301}".len();
        assert_eq!(byte_range(draft, 1..3), Some(start..end));
        assert_eq!(byte_range(draft, 9..9), Some(draft.len()..draft.len()));
        assert_eq!(byte_range(draft, 50..50), None);
    }
}
