use super::{Action, Campfire};
use crate::localization::tr;
use crate::networking::room::{self, ChatMessage, Command};
use crate::ui::controls::{self, Icon};
use crate::ui::keyboard::menu;
use crate::ui::theme::{self, accent_color, background_color, muted_text_color, surface_color};
use eframe::egui::{self, Color32, RichText};
use std::time::{Duration, Instant};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(super) struct ChatState {
    pub(super) timeline: super::chat_timeline::ChatTimeline,
    pub(super) reactions: super::reactions::ReactionState,
    pub(super) channel: crate::chat::channels::TextChannel,
    pub(super) history_room: Option<String>,
    pub(super) history_own_id: String,
    pub(super) read_suspended_until: Option<Instant>,
    pub(super) read_markers_need_reconcile: bool,
    pub(super) messages: Vec<ChatMessage>,
    pub(super) seen: HashSet<crate::chat::MessageKey>,
    pub(super) received_at: HashMap<crate::chat::MessageKey, u64>,
    pub(super) downloaded: HashMap<String, std::path::PathBuf>,
    pub(super) downloads:
        HashMap<String, Arc<crate::networking::files::progress::TransferProgress>>,
    pub(super) automatic_images: super::automatic_images::AutomaticImages,
    pub(super) file_verifications: HashMap<String, crate::ui::file_transfer::VerificationStatus>,
    pub(super) draft: String,
    pub(super) mention_query: String,
    pub(super) reply_to: Option<crate::chat::replies::ReplyReference>,
    pub(super) media_picker: crate::ui::chat::media::ChatMediaPicker,
    pub(super) history_search: crate::ui::chat::search::ChatSearch,
    pub(super) attachments: crate::ui::chat::attachments::RoomAttachments,
    pub(super) video_previews: crate::ui::chat::video_links::VideoPreviews,
    pub(super) pinned_messages_open: bool,
    pub(super) shared_pins_selected: bool,
    pub(super) message_scroll_target: Option<crate::chat::MessageKey>,
    pub(super) message_highlight: Option<(crate::chat::MessageKey, Instant)>,
}

impl ChatState {
    pub(super) fn forget_local_copy(
        &mut self,
        attachment_id: &str,
        removed: &std::path::Path,
    ) -> bool {
        if self
            .downloaded
            .get(attachment_id)
            .is_none_or(|path| path != removed)
        {
            return false;
        }
        self.downloaded.remove(attachment_id);
        self.downloads.remove(attachment_id);
        self.file_verifications.remove(attachment_id);
        self.attachments.reset_room();
        true
    }

    pub(super) fn discard_old_history(&mut self, cutoff: u64) {
        self.read_markers_need_reconcile = true;
        if let Some(index) = &mut self.timeline.index {
            index.prune(cutoff);
            self.timeline.invalidate_layout();
        }
        let received_at = &self.received_at;
        let index = &self.timeline.index;
        self.messages.retain(|message| {
            if let Some(index) = index {
                return index
                    .location(&crate::chat::MessageKey::from(message))
                    .is_some();
            }
            received_at
                .get(&crate::chat::MessageKey::from(message))
                .copied()
                .unwrap_or(message.timestamp)
                >= cutoff
        });
        let retained_keys: HashSet<_> = self
            .messages
            .iter()
            .map(crate::chat::MessageKey::from)
            .collect();
        self.received_at
            .retain(|key, _| retained_keys.contains(key));
        self.seen.retain(|key| retained_keys.contains(key));
        if let Some(index) = &self.timeline.index {
            self.reactions
                .book
                .retain_messages(&index.keys().cloned().collect());
        } else {
            self.reactions.book.retain_messages(&retained_keys);
        }
        if self.reply_to.as_ref().is_some_and(|reference| {
            let (author, id) = reference.key();
            !self.timeline.index.as_ref().is_some_and(|index| {
                index
                    .location(&crate::chat::MessageKey::from_parts(author, id))
                    .is_some()
            }) && !self
                .messages
                .iter()
                .any(|message| reference.key() == (message.author.as_str(), message.id.as_str()))
        }) {
            self.reply_to = None;
        }
        if self.message_scroll_target.as_ref().is_some_and(|key| {
            !retained_keys.contains(key)
                && !self
                    .timeline
                    .index
                    .as_ref()
                    .is_some_and(|index| index.location(key).is_some())
        }) {
            self.message_scroll_target = None;
        }
        if self.message_highlight.as_ref().is_some_and(|(key, _)| {
            !retained_keys.contains(key)
                && !self
                    .timeline
                    .index
                    .as_ref()
                    .is_some_and(|index| index.location(key).is_some())
        }) {
            self.message_highlight = None;
        }
        self.history_search.reset_room();
        self.attachments.reset_room();
    }
    pub(super) fn new(media_directory: std::path::PathBuf) -> Self {
        Self {
            timeline: Default::default(),
            channel: Default::default(),
            reactions: Default::default(),
            history_room: None,
            history_own_id: String::new(),
            read_suspended_until: None,
            read_markers_need_reconcile: false,
            messages: vec![],
            seen: HashSet::new(),
            received_at: HashMap::new(),
            downloaded: HashMap::new(),
            downloads: HashMap::new(),
            automatic_images: Default::default(),
            file_verifications: HashMap::new(),
            draft: String::new(),
            mention_query: String::new(),
            reply_to: None,
            media_picker: crate::ui::chat::media::ChatMediaPicker::new(media_directory),
            history_search: crate::ui::chat::search::ChatSearch::default(),
            attachments: crate::ui::chat::attachments::RoomAttachments::default(),
            video_previews: Default::default(),
            pinned_messages_open: false,
            shared_pins_selected: true,
            message_scroll_target: None,
            message_highlight: None,
        }
    }

    pub(super) fn clear_history(&mut self) {
        self.timeline = Default::default();
        self.history_room = None;
        self.history_own_id.clear();
        self.read_suspended_until = None;
        self.read_markers_need_reconcile = false;
        self.messages.clear();
        self.reactions = Default::default();
        self.seen.clear();
        self.received_at.clear();
        self.downloaded.clear();
        self.downloads.clear();
        self.automatic_images = Default::default();
        self.file_verifications.clear();
    }

    pub(super) fn close_room(&mut self) {
        self.mention_query.clear();
        self.pinned_messages_open = false;
        self.attachments.reset_room();
        self.media_picker.reset_room();
        self.history_search.reset_room();
        self.message_scroll_target = None;
        self.message_highlight = None;
        self.draft.clear();
        self.reply_to = None;
    }
}

impl Campfire {
    pub(super) fn open_all_history(&mut self) {
        self.chat.history_search.close();
        self.all_history.open(
            self.settings
                .rooms
                .iter()
                .map(|room| (room.id.clone(), room.name.clone()))
                .collect(),
        );
    }

    pub(super) fn send_message(&mut self) {
        if self.chat.draft.trim().is_empty() && self.chat.media_picker.selected().is_none() {
            return;
        }
        if self.chat.draft.trim_end().len() > room::MAX_CHAT_MESSAGE_BYTES {
            self.status = tr!(message_too_long_shorten_it_or_send_it_as).into();
            return;
        }
        if let Some(handle) = &self.room.handle {
            match handle.commands.try_send(Command::Text {
                channel: self.chat.channel,
                text: self.chat.draft.trim_end().to_owned(),
                media: self.chat.media_picker.selected().cloned(),
                reply_to: self.chat.reply_to.clone(),
            }) {
                Ok(()) => {
                    self.chat.draft.clear();
                    self.chat.reply_to = None;
                    self.chat.media_picker.clear_selection();
                    self.chat.media_picker.close_panel();
                    self.remember_draft();
                }
                Err(_) => self.status = tr!(message_failed_to_send_check_your_connection).into(),
            }
        }
    }

    pub(super) fn remember_draft(&mut self) {
        if let Some(room_id) = &self.room.id
            && self
                .settings
                .drafts
                .remember(&self.chat.channel.scope(room_id), &self.chat.draft)
        {
            self.settings_changed_at = Some(Instant::now());
        }
    }

    pub(super) fn draw_chat(&mut self, interface: &mut egui::Ui) {
        self.chat.attachments.poll_inline_images(interface.ctx());
        self.chat.video_previews.poll(interface.ctx());
        if let Err(error) = self
            .chat
            .timeline
            .poll(&mut self.chat.messages, &mut self.chat.downloaded)
        {
            self.status = error.to_string();
        }
        let talk = self.active_talk_shortcut();
        self.reveal_pending_message_channel();
        let channel = self.chat.channel;
        let mention_names = self.mention_names();
        let composer_maximum_height = (interface.available_height() * 0.45).clamp(48.0, 160.0);
        egui::Panel::bottom("composer")
            .frame(egui::Frame::new().fill(background_color()).inner_margin(9))
            .show(interface, |interface| {
                let room_ready = self.room.id.is_some();
                egui::Frame::new()
                    .fill(theme::control_surface_color())
                    .corner_radius(13)
                    .inner_margin(6)
                    .show(interface, |interface| {
                        if let Some(reference) = &self.chat.reply_to {
                            let original =
                                self.chat.messages.iter().find(|message| {
                                    reference.points_to(&message.author, &message.id)
                                });
                            if crate::ui::chat::replies::show_draft(interface, original) {
                                self.chat.reply_to = None;
                            }
                        }
                        self.chat.media_picker.show_selection(interface);
                        interface.horizontal(|interface| {
                            if interface
                                .add_enabled_ui(room_ready, |interface| {
                                    controls::toolbar_icon(
                                        interface,
                                        Icon::Plus,
                                        false,
                                        false,
                                        tr!(attach_or_drag_a_file),
                                    )
                                    .clicked()
                                })
                                .inner
                            {
                                self.actions.push(Action::Attach);
                            }
                            let tools_width = 4.0 * (34.0 + interface.spacing().item_spacing.x);
                            let editor_width =
                                (interface.available_width() - tools_width).max(80.0);
                            let mut editor =
                                interface
                                    .add_enabled_ui(room_ready, |interface| {
                                        let field = controls::message_editor(
                                            &mut self.chat.draft,
                                            editor_width,
                                        )
                                        .hint_text(if editor_width < 160.0 {
                                            format!("#{}", channel.label().to_lowercase())
                                        } else {
                                            tr!(message_2,
                                                channel.label().to_lowercase()
                                            )
                                        });
                                        controls::bounded_editor(
                                            interface,
                                            "room_composer_scroll",
                                            editor_width,
                                            composer_maximum_height,
                                            field,
                                        )
                                        .inner
                                    })
                                    .inner;
                            let response = editor.response.clone();
                            #[cfg(windows)]
                            if room_ready
                                && response.has_focus()
                                && interface.input(|input| input.events.iter().any(|event| matches!(
                                    event, egui::Event::Key { key: egui::Key::V, pressed: true, modifiers, .. } if modifiers.ctrl && !modifiers.alt
                                )))
                            {
                                self.actions.push(Action::PasteRoomImage);
                            }
                            if response.changed() {
                                self.remember_draft();
                            }
                            let mention_inserted =
                                room_ready && self.draw_mention_picker(interface, &mut editor);
                            let can_send = room_ready
                                && (!self.chat.draft.trim().is_empty()
                                    || self.chat.media_picker.selected().is_some());
                            if can_send
                                && !mention_inserted
                                && response.has_focus()
                                && interface.input(|input| {
                                    input.key_pressed(egui::Key::Enter) && !input.modifiers.shift
                                })
                            {
                                self.actions.push(Action::Send);
                            }
                            if let Some(emoji) = interface
                                .add_enabled_ui(room_ready, |interface| {
                                    self.chat.media_picker.show_toolbar(interface)
                                })
                                .inner
                            {
                                if self.chat.draft.len() + emoji.len()
                                    <= room::MAX_CHAT_MESSAGE_BYTES
                                {
                                    self.chat.draft.push_str(emoji);
                                    self.remember_draft();
                                }
                                response.request_focus();
                            }
                            if interface
                                .add_enabled_ui(can_send, |interface| {
                                    controls::toolbar_icon(
                                        interface,
                                        Icon::Send,
                                        false,
                                        true,
                                        tr!(send_enter),
                                    )
                                    .clicked()
                                })
                                .inner
                            {
                                self.actions.push(Action::Send);
                                response.request_focus();
                            }
                        });
                    });
            });
        self.draw_unread_banner(interface);
        let first_unread = self
            .chat
            .history_room
            .as_ref()
            .and_then(|room_id| self.settings.read_markers.first(&channel.scope(room_id)))
            .cloned();
        let had_scroll_target = self.chat.message_scroll_target.is_some();
        let viewport_height = interface.available_height();
        self.chat.timeline.configure(
            channel,
            interface.available_width(),
            self.settings.chat_density.message_gap(),
        );
        let target_row = self
            .chat
            .message_scroll_target
            .as_ref()
            .and_then(|target| self.chat.timeline.index.as_ref()?.location(target))
            .filter(|(target_channel, _)| *target_channel == channel)
            .map(|(_, row)| row);
        let initial_scroll = self.chat.timeline.initial_scroll(channel, viewport_height);
        let corrected_scroll = self
            .chat
            .timeline
            .corrected_scroll
            .take()
            .filter(|(corrected_channel, _)| *corrected_channel == channel)
            .map(|(_, offset)| offset);
        let requested_scroll = target_row
            .map(|row| (self.chat.timeline.offset(channel, row) - viewport_height * 0.4).max(0.0))
            .or(corrected_scroll)
            .or(initial_scroll);
        let mut scroll_area = egui::ScrollArea::vertical()
            .id_salt(("room_messages", self.chat.history_room.as_deref(), channel))
            .min_scrolled_height(0.0)
            .stick_to_bottom(self.chat.message_scroll_target.is_none())
            .auto_shrink([false, false]);
        if let Some(offset) = requested_scroll {
            scroll_area = scroll_area.vertical_scroll_offset(offset);
        }
        let mut wanted = Vec::new();
        let mut anchor_shift = 0.0;
        let mut painted_offset = 0.0;
        let scroll = scroll_area.show_viewport(interface, |interface, viewport| {
                painted_offset = viewport.min.y;
                let can_reply = self.room.id.is_some() && self.room.handle.is_some();
                let room_creator = self.is_room_creator();
                let range = self.chat.timeline.index.as_ref().map(|index| {
                    let range = self.chat.timeline.visible(channel, viewport);
                    wanted.extend(index.rows(channel)[range.clone()].iter().cloned());
                    range
                });
                if self.chat.timeline.index.as_ref().map_or_else(
                    || !self.chat.messages.iter().any(|message| message.channel == channel),
                    |index| index.rows(channel).is_empty(),
                ) {
                    interface.add_space(25.0);
                    interface.heading(tr!(welcome_to, channel.label().to_lowercase()));
                    interface.label(
                        RichText::new(
                            tr!(this_is_the_beginning_of_your_conversation_you_can),
                        )
                        .color(muted_text_color()),
                    );
                    interface.add_space(20.0);
                }
                let mut originals = HashMap::new();
                if self.chat.messages.iter().any(|message| message.reply_to.is_some()) {
                    originals.extend(self.chat.messages.iter().map(|message| {
                        ((message.author.as_str(), message.id.as_str()), message)
                    }));
                }
                let cached = self.chat.messages.iter().map(|message| (crate::chat::MessageKey::from(message), message)).collect::<HashMap<_, _>>();
                let mut rows = Vec::new();
                let anchor = self.chat.timeline.row_at(channel, viewport.min.y);
                if let Some(range) = &range {
                    interface.add_space(self.chat.timeline.offset(channel, range.start));
                    rows.extend(wanted.iter().zip(range.clone()).map(|(row, ordinal)| (Some(ordinal), cached.get(&row.key).copied())));
                } else {
                    rows.extend(self.chat.messages.iter().filter(|message| message.channel == channel).map(|message| (None, Some(message))));
                }
                for (ordinal, message) in rows {
                    let Some(message) = message else {
                        if let Some(ordinal) = ordinal {
                            interface.add_space(self.chat.timeline.offset(channel, ordinal + 1) - self.chat.timeline.offset(channel, ordinal));
                        }
                        continue;
                    };
                    let row_start = interface.next_widget_position().y;
                    if first_unread.as_ref().is_some_and(|key| key.matches(message)) {
                        interface.separator();
                        interface.colored_label(theme::danger_color(), tr!(new_messages));
                    }
                    interface.add_space(self.settings.chat_density.message_gap());
                    let highlight = self.chat.message_highlight.as_ref().is_some_and(|(key, time)| {
                        key.matches(message) && time.elapsed() < Duration::from_secs(6)
                    });
                    let mentioned = message.author != self.room.own_id && !message.is_deleted()
                        && crate::chat::mentions::addresses(&message.text, &self.room.own_id);
                    let row = interface.push_id((&message.author, &message.id), |interface| egui::Frame::new()
                        .fill(if highlight {
                            Color32::from_rgb(59, 48, 31)
                        } else if mentioned {
                            theme::selection_surface_color()
                        } else {
                            Color32::TRANSPARENT
                        })
                        .inner_margin(self.settings.chat_density.message_margin())
                        .show(interface, |interface| {
                            if let Some(reference) = &message.reply_to {
                                let original = originals.get(&reference.key()).copied();
                                if crate::ui::chat::replies::show_original(interface, original)
                                    && let (Some(room_id), Some(original)) = (&self.room.id, original)
                                {
                                    self.actions.push(Action::JumpToMessage {
                                        room_id: room_id.clone(),
                                        message_key: crate::chat::MessageKey::from(original),
                                    });
                                }
                            }
                            if !message.is_deleted() && self.chat.history_room.as_ref().is_some_and(|room_id| self.settings.pinned_messages.contains(room_id, &crate::chat::MessageKey::from(message))) {
                                interface.small(egui::RichText::new(tr!(pinned_for_you)).color(accent_color()));
                            }
                            if self.chat.history_room.as_ref().is_some_and(|room_id| self.history_storage.message_is_pending(room_id, &crate::chat::MessageKey::from(message))) {
                                interface.small(egui::RichText::new(tr!(waiting_to_be_saved)).color(muted_text_color()));
                            }
                            let replied = crate::ui::chat::layout::show_message(
                                interface,
                                self.settings.chat_density,
                                message,
                                can_reply && !message.is_deleted(),
                                &mention_names,
                                |interface| super::profile_avatar::show_chat_avatar(
                                    interface, message, &self.room, &self.settings.friends, &self.friend_avatars.images,
                                ),
                                |interface| {
                                    self.chat.video_previews.show(interface, &message.text);
                                    if let Some(media) = &message.media {
                                        self.chat.media_picker.show_message(interface, &crate::chat::MessageKey::from(message), media);
                                    }
                                    for file in message.files() {
                                        egui::Frame::new()
                                            .fill(surface_color())
                                            .corner_radius(10)
                                            .inner_margin(12)
                                            .show(interface, |interface| {
                                                let outgoing = message.author == self.room.own_id;
                                                self.chat.attachments.show_inline_image(interface, &self.paths.files, file, outgoing);
                                                if !self.chat.attachments.show_image_link(interface, &self.paths.files, file, outgoing, &file.name) {
                                                    interface.label(RichText::new(&file.name).color(accent_color()));
                                                }
                                                let size = if file.size < 1024 {
                                                    tr!(b, file.size)
                                                } else if file.size < 1_048_576 {
                                                    tr!(kb, file.size as f64 / 1024.0)
                                                } else if file.size < 1_073_741_824 {
                                                    tr!(mb, file.size as f64 / 1_048_576.0)
                                                } else {
                                                    tr!(gb, file.size as f64 / 1_073_741_824.0)
                                                };
                                                interface.label(
                                                    RichText::new(size).size(11.0).color(muted_text_color()),
                                                );
                                                if let Some(path) = self.chat.downloaded.get(&file.id) {
                                                    if interface
                                                        .small_button(tr!(show_in_folder))
                                                        .clicked()
                                                    {
                                                        self.actions
                                                            .push(Action::Reveal(path.clone()));
                                                    }
                                                    if crate::ui::file_transfer::verification_button(interface, self.chat.file_verifications.get(&file.id))
                                                        && let Some(handle) = &self.room.handle
                                                        && handle.commands.try_send(Command::VerifyFile(file.clone())).is_ok()
                                                    {
                                                        self.chat.file_verifications.insert(file.id.clone(), crate::ui::file_transfer::VerificationStatus::Checking);
                                                    }
                                                } else if message.author == self.room.own_id {
                                                    interface.small(tr!(sent_file));
                                                } else if crate::ui::file_transfer::download_button(
                                                    interface,
                                                    self.chat.downloads.get(&file.id),
                                                ) && let Some(handle) = &self.room.handle
                                                {
                                                    let _ = handle.commands.try_send(
                                                        Command::Download {
                                                            peer: message.author.clone(),
                                                            attachment: file.clone(),
                                                        },
                                                    );
                                                }
                                                if message.author == self.room.own_id
                                                    && let Some(handle) = &self.room.handle
                                                {
                                                    crate::ui::file_transfer::show_uploads(
                                                        interface,
                                                        &handle.uploads.for_attachment(&file.id),
                                                        &self.room.members,
                                                    );
                                                }
                                            });
                                    }
                                },
                            );
                            if let Some(change) = crate::ui::chat::reactions::show(interface, &self.chat.reactions.book, message, &self.room.own_id, &mention_names, can_reply && self.chat.reactions.writable)
                                && let Some(room_id) = &self.room.id {
                                self.actions.push(Action::SetReaction { room_id: room_id.clone(), change });
                            }
                            replied
                        })).inner;
                    if row.inner {
                        self.actions.push(Action::ReplyTo(
                            crate::chat::replies::ReplyReference::new(&message.author, &message.id),
                        ));
                    }
                    if can_reply && !message.is_deleted() {
                        let menu_id = interface.make_persistent_id(("message_menu", &message.author, &message.id));
                        menu::over_children(interface, &row.response, menu_id, &tr!(actions_for_message_from, message.name), talk, |interface| {
                            let key = crate::chat::MessageKey::from(message);
                            if self.chat.reactions.writable && let Some(room_id) = &self.room.id {
                                interface.menu_button(tr!(add_reaction), |interface| {
                                    for emoji in crate::chat::reactions::ReactionEmoji::ALL {
                                        let mine = self.chat.reactions.book.contains(&key, emoji, &self.room.own_id);
                                        if interface.selectable_label(mine, emoji.label()).clicked() {
                                            self.actions.push(Action::SetReaction { room_id: room_id.clone(), change: crate::chat::reactions::ReactionChange { target: key.clone(), emoji, enabled: !mine } });
                                            interface.close();
                                        }
                                    }
                                });
                            }
                            if let Some(room_id) = &self.room.id {
                                if room_creator && self.chat.history_room.as_deref() == Some(room_id.as_str()) {
                                    let pinned = self.room.shared_pins.iter().any(|pin| pin.key == key && pin.pinned);
                                    if interface.button(if pinned { tr!(unpin_for_room) } else { tr!(pin_for_room) }).clicked() {
                                        self.actions.push(Action::SetSharedPin {room_id: room_id.clone(), key: key.clone(), pinned: !pinned});
                                        interface.close();
                                    }
                                }
                                let pinned = self.settings.pinned_messages.contains(room_id, &key);
                                if interface.button(if pinned { tr!(remove_my_pin) } else { tr!(pin_for_myself) }).clicked() {
                                    self.actions.push(Action::SetMessagePinned { room_id: room_id.clone(), key: key.clone(), pinned: !pinned });
                                    interface.close();
                                }
                            }
                            if interface.button(tr!(reply)).clicked() {
                                self.actions.push(Action::ReplyTo(crate::chat::replies::ReplyReference::new(&message.author, &message.id)));
                                interface.close();
                            }
                            if message.author == self.room.own_id && let Some(room_id) = &self.room.id {
                                if interface.button(tr!(edit_message)).clicked() {
                                    self.actions.push(Action::EditMessage { room_id: room_id.clone(), key: key.clone() });
                                    interface.close();
                                }
                                if interface.button(tr!(delete_message)).clicked() {
                                    self.actions.push(Action::DeleteMessage { room_id: room_id.clone(), key });
                                    interface.close();
                                }
                            }
                        });
                    }
                    if self.chat.message_scroll_target.as_ref().is_some_and(|key| key.matches(message)) {
                        if let Some((key, shown_at)) = &mut self.chat.message_highlight
                            && key.matches(message)
                        {
                            *shown_at = Instant::now();
                        }
                        row.response.scroll_to_me(Some(egui::Align::Center));
                        let animation = interface.style().scroll_animation.duration.max.clamp(0.0, 1.0);
                        self.chat.read_suspended_until = Some(Instant::now() + Duration::from_secs_f32(animation + 0.1));
                        self.chat.message_scroll_target = None;
                    }
                    if let Some(ordinal) = ordinal {
                        let previous = self.chat.timeline.offset(channel, ordinal + 1) - self.chat.timeline.offset(channel, ordinal);
                        self.chat.timeline.measure(channel, ordinal, interface.next_widget_position().y - row_start);
                        if ordinal < anchor {
                            anchor_shift += self.chat.timeline.offset(channel, ordinal + 1)
                                - self.chat.timeline.offset(channel, ordinal) - previous;
                        }
                    }
                }
                if let (Some(range), Some(index)) = (range, &self.chat.timeline.index) {
                    interface.add_space(self.chat.timeline.offset(channel, index.rows(channel).len()) - self.chat.timeline.offset(channel, range.end));
                }
            });
        let bottom_offset = (scroll.content_size.y - scroll.inner_rect.height()).max(0.0);
        let at_bottom = scroll.state.offset.y >= bottom_offset - 2.0;
        let painted_distance_from_bottom = (painted_offset - bottom_offset).abs();
        #[cfg(all(test, windows))]
        {
            self.chat.timeline.painted_distance_from_bottom = painted_distance_from_bottom;
        }
        let needs_bottom_reflow = !had_scroll_target
            && (initial_scroll.is_some() || at_bottom)
            && painted_distance_from_bottom > 1.0;
        if needs_bottom_reflow {
            // egui applies the bottom offset after drawing the rows. Redraw from
            // that offset before presenting a frame laid out at the old position.
            if (scroll.state.offset.y - bottom_offset).abs() > 1.0 {
                self.chat.timeline.corrected_scroll = Some((channel, bottom_offset));
            }
            interface
                .ctx()
                .request_discard("Room chat bottom moved during layout");
            interface.ctx().request_repaint();
        } else if !at_bottom && !had_scroll_target && anchor_shift.abs() > 0.5 {
            self.chat.timeline.corrected_scroll =
                Some((channel, (scroll.state.offset.y + anchor_shift).max(0.0)));
            interface.ctx().request_repaint();
        }
        if self.chat.timeline.index.is_some()
            && let Some(room_id) = &self.chat.history_room
        {
            if let Some(index) = &self.chat.timeline.index {
                let visible_keys = wanted.iter().map(|row| &row.key).collect::<HashSet<_>>();
                let references = self
                    .chat
                    .messages
                    .iter()
                    .filter(|message| {
                        visible_keys.contains(&crate::chat::MessageKey::from(*message))
                    })
                    .filter_map(|message| message.reply_to.as_ref())
                    .chain(self.chat.reply_to.iter())
                    .map(|reference| {
                        let (author, id) = reference.key();
                        crate::chat::MessageKey::from_parts(author, id)
                    });
                let related: Vec<_> = self
                    .message_change_target()
                    .cloned()
                    .into_iter()
                    .chain(references)
                    .chain(self.chat.timeline.pin_previews.iter().cloned())
                    .filter_map(|key| index.row(&key).cloned())
                    .take(128)
                    .collect();
                wanted.extend(related);
            }
            self.chat.timeline.request(
                &self.history_storage,
                room_id,
                wanted,
                &mut self.chat.messages,
                &self.paths.files,
                interface.ctx(),
            );
        }
        let scrolling = had_scroll_target
            || self
                .chat
                .read_suspended_until
                .is_some_and(|until| Instant::now() < until);
        if at_bottom
            && !needs_bottom_reflow
            && !scrolling
            && self.chat.timeline.index.as_ref().is_none_or(|index| {
                index.rows(channel).last().is_none_or(|row| {
                    self.chat
                        .messages
                        .iter()
                        .any(|message| row.key.matches(message))
                })
            })
            && scroll.inner_rect.height() > 24.0
            && self.can_read_chat(interface)
            && let Some(room_id) = self.chat.history_room.clone()
        {
            self.mark_channel_read(&room_id, channel);
        }
    }
}
