use super::{Campfire, Settings};
use crate::localization::tr;
use crate::{
    chat::direct_messages::{Delivery, Entry, MAX_TEXT_BYTES, Message},
    networking::contacts::{Command, DirectEvent},
};
use eframe::egui;
use iroh::EndpointId;
use std::collections::HashSet;
use tokio::sync::mpsc::Sender;

#[derive(Default)]
pub(super) struct DirectChat {
    conversation: Option<Conversation>,
    unread: HashSet<EndpointId>,
}

impl DirectChat {
    pub(super) fn is_open(&self) -> bool {
        self.conversation.is_some()
    }
}

struct Conversation {
    contact: EndpointId,
    entries: Vec<Entry>,
    draft: String,
    sending: Option<(String, bool)>,
    loading: bool,
    status: Option<String>,
}

impl Conversation {
    fn apply_entry(&mut self, entry: Entry) {
        if let Some(saved) = self
            .entries
            .iter_mut()
            .find(|saved| saved.same_message(&entry))
        {
            if saved.delivery != Delivery::Delivered {
                *saved = entry;
            }
        } else {
            self.entries.push(entry);
        }
    }

    fn send(&mut self, commands: &Sender<Command>, message: Message, from_draft: bool) {
        let message_id = message.id.clone();
        if commands
            .try_send(Command::SendDirectText {
                contact: self.contact,
                message,
            })
            .is_ok()
        {
            self.sending = Some((message_id, from_draft));
            self.status = None;
        } else {
            self.status = Some(tr!(the_send_queue_is_unavailable_you_can_retry).into());
        }
    }
}

impl DirectChat {
    fn acknowledge_visible(
        &mut self,
        context: &egui::Context,
        contact: EndpointId,
        rendered: bool,
        at_bottom: bool,
        obstructed: bool,
    ) {
        let foreground =
            context.input(|input| input.focused && input.viewport().visible() != Some(false));
        if rendered
            && at_bottom
            && foreground
            && !obstructed
            && !egui::Popup::is_any_open(context)
            && context.memory(|memory| memory.top_modal_layer().is_none())
        {
            self.unread.remove(&contact);
        }
    }

    pub(super) fn has_unread(&self, contact: EndpointId) -> bool {
        self.unread.contains(&contact)
    }

    pub(super) fn handle(&mut self, event: DirectEvent, settings: &Settings) {
        let contact = match &event {
            DirectEvent::History { contact, .. }
            | DirectEvent::Received { contact, .. }
            | DirectEvent::Sent { contact, .. } => *contact,
        };
        if !settings.accepts_contact(&contact.to_string()) {
            return;
        }
        if matches!(&event, DirectEvent::Received { .. }) {
            self.unread.insert(contact);
        }
        let Some(conversation) = self
            .conversation
            .as_mut()
            .filter(|conversation| conversation.contact == contact)
        else {
            return;
        };
        match event {
            DirectEvent::History { entries, .. } => {
                conversation.loading = false;
                match entries {
                    Ok(entries) => {
                        let newer = std::mem::replace(&mut conversation.entries, entries);
                        for entry in newer {
                            conversation.apply_entry(entry);
                        }
                    }
                    Err(error) => conversation.status = Some(error),
                }
            }
            DirectEvent::Received { entry, .. } => conversation.apply_entry(entry),
            DirectEvent::Sent {
                message_id, entry, ..
            } => {
                if let Some((_, from_draft)) = conversation
                    .sending
                    .take_if(|(pending_id, _)| *pending_id == message_id)
                    && from_draft
                    && entry.is_ok()
                {
                    conversation.draft.clear();
                }
                match entry {
                    Ok(entry) => conversation.apply_entry(entry),
                    Err(error) => conversation.status = Some(error),
                }
            }
        }
    }
}

impl Campfire {
    pub(super) fn open_direct_chat(&mut self, contact: EndpointId) {
        if self
            .direct_chat
            .conversation
            .as_ref()
            .is_some_and(|conversation| conversation.contact == contact)
        {
            return;
        }
        if self
            .contacts
            .commands
            .try_send(Command::ReadDirectHistory(contact))
            .is_err()
        {
            self.status = tr!(friends_list_is_still_connecting).into();
            return;
        }
        self.direct_chat.conversation = Some(Conversation {
            contact,
            entries: Vec::new(),
            draft: String::new(),
            sending: None,
            loading: true,
            status: None,
        });
    }

    pub(super) fn draw_direct_chat(&mut self, context: &egui::Context) {
        let obstructed = self.message_changes.has_dialog()
            || self.share_dialog
            || self.room_dialog
            || self.invite_dialog
            || self.profile_card.is_some()
            || self.contact_removal.is_some()
            || self.friend_request.is_some()
            || self.call.selection.is_some()
            || self.missed_calls_dialog
            || self.file_drop.pending.is_some()
            || !self.room.admission_requests.is_empty()
            || self.chat.history_search.is_open()
            || self.all_history.is_open()
            || self.chat.attachments.is_open()
            || self.chat.pinned_messages_open;
        let Some(conversation) = &mut self.direct_chat.conversation else {
            return;
        };
        let Some(friend) = self
            .settings
            .friends
            .iter()
            .find(|friend| friend.address.id == conversation.contact)
        else {
            self.direct_chat.conversation = None;
            return;
        };
        if self.fullscreen || self.settings_dialog || self.call.incoming_call.is_some() {
            return;
        }
        let mut open = true;
        let mut retry = None;
        let commands = &self.contacts.commands;
        self.chat.video_previews.poll(context);
        let timezone = jiff::tz::TimeZone::system();
        let mut at_bottom = false;
        let window = crate::ui::dialog::window(context, tr!(direct_messages))
            .id(egui::Id::new(("direct_chat", conversation.contact)))
            .open(&mut open)
            .default_width(480.0)
            .collapsible(false)
            .show(context, |interface| {
                interface.strong(&friend.name);
                if conversation.loading {
                    interface.spinner();
                } else if conversation.entries.is_empty() {
                    interface.weak(tr!(no_messages_yet));
                }
                let history = egui::ScrollArea::vertical()
                    .max_height((context.content_rect().height() - 400.0).clamp(60.0, 340.0))
                    .min_scrolled_height(0.0)
                    .stick_to_bottom(true)
                    .show(interface, |interface| {
                        for entry in &conversation.entries {
                            interface.horizontal_wrapped(|interface| {
                                interface.strong(if entry.delivery == Delivery::Received {
                                    &friend.name
                                } else {
                                    tr!(you_2)
                                });
                                interface.weak(crate::ui::message_time::format_local_date_time(
                                    entry.message.timestamp,
                                    timezone.clone(),
                                ));
                            });
                            crate::ui::chat::formatting::show(interface, &entry.message.text);
                            self.chat
                                .video_previews
                                .show(interface, &entry.message.text);
                            if entry.delivery == Delivery::Pending {
                                interface.horizontal(|interface| {
                                    interface.weak(tr!(awaiting_delivery));
                                    if interface
                                        .add_enabled(
                                            conversation.sending.is_none(),
                                            egui::Button::new(tr!(retry)),
                                        )
                                        .clicked()
                                    {
                                        retry = Some(entry.message.clone());
                                    }
                                });
                            }
                            interface.add_space(8.0);
                        }
                    });
                at_bottom = history.state.offset.y + history.inner_rect.height()
                    >= history.content_size.y - 2.0;
                if let Some(message) = retry {
                    conversation.send(commands, message, false);
                }
                interface.separator();
                let editable = conversation.sending.is_none() && !conversation.loading;
                let composer = interface
                    .add_enabled_ui(editable, |interface| {
                        let width = interface.available_width();
                        let field = egui::TextEdit::multiline(&mut conversation.draft)
                            .hint_text(tr!(direct_message))
                            .desired_rows(3)
                            .desired_width(width);
                        crate::ui::controls::bounded_editor(
                            interface,
                            "direct_composer_scroll",
                            width,
                            100.0,
                            field,
                        )
                        .inner
                        .response
                    })
                    .inner;
                let text = conversation.draft.trim();
                let fits = text.len() <= MAX_TEXT_BYTES;
                if !fits {
                    interface
                        .colored_label(interface.visuals().error_fg_color, tr!(message_too_long));
                }
                let ready = editable && fits && !text.is_empty();
                let shortcut = ready
                    && composer.has_focus()
                    && interface.input_mut(|input| {
                        input.consume_key(egui::Modifiers::CTRL, egui::Key::Enter)
                    });
                if interface
                    .add_enabled(ready, egui::Button::new(tr!(send)))
                    .clicked()
                    || shortcut
                {
                    match Message::new(text) {
                        Ok(message) => conversation.send(commands, message, true),
                        Err(error) => conversation.status = Some(error.to_string()),
                    }
                }
                if conversation.sending.is_some() {
                    interface.weak(tr!(sending));
                }
                if let Some(status) = &conversation.status {
                    interface.label(status);
                }
            });
        let contact = conversation.contact;
        let rendered =
            open && !conversation.loading && window.is_some_and(|window| window.inner.is_some());
        self.direct_chat
            .acknowledge_visible(context, contact, rendered, at_bottom, obstructed);
        if !open {
            self.direct_chat.conversation = None;
        }
    }
}

#[cfg(test)]
mod tests;
