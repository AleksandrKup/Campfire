use crate::chat::channels::label as channel_label;
use crate::localization::tr;
use campfire_application::chat::attachment_offer::{AttachmentOffer, AttachmentOutbox};
use eframe::egui::{self, Align2, Color32, RichText};
use std::{collections::HashSet, path::PathBuf, sync::Arc};

pub struct PendingFiles {
    pub room_id: String,
    room_name: String,
    offer: AttachmentOffer,
}

impl PendingFiles {
    pub(crate) fn channel(&self) -> crate::chat::channels::TextChannel {
        self.offer.channel
    }

    pub(crate) fn enqueue(self, outbox: &impl AttachmentOutbox) -> (usize, Option<Self>) {
        let Self {
            room_id,
            room_name,
            offer,
        } = self;
        let count = offer.count();
        match outbox.try_offer(offer) {
            Ok(()) => (count, None),
            Err(offer) => (
                0,
                Some(Self {
                    room_id,
                    room_name,
                    offer,
                }),
            ),
        }
    }
}

#[derive(Default)]
pub struct FileDrop {
    pub pending: Option<PendingFiles>,
}

impl FileDrop {
    pub fn select(
        &mut self,
        paths: Vec<PathBuf>,
        room: (&str, &str, crate::chat::channels::TextChannel),
    ) -> Result<(), String> {
        self.select_sources(paths, None, room)
    }

    #[cfg(windows)]
    pub(crate) fn select_clipboard_image(
        &mut self,
        image: Arc<[u8]>,
        room: (&str, &str, crate::chat::channels::TextChannel),
    ) -> Result<(), String> {
        self.select_sources(Vec::new(), Some(image), room)
    }

    fn select_sources(
        &mut self,
        paths: Vec<PathBuf>,
        clipboard_image: Option<Arc<[u8]>>,
        room: (&str, &str, crate::chat::channels::TextChannel),
    ) -> Result<(), String> {
        let (room_id, room_name, channel) = room;
        let same_destination = self
            .pending
            .as_ref()
            .is_some_and(|pending| pending.room_id == room_id && pending.channel() == channel);
        let mut combined = if same_destination {
            self.pending.as_ref().unwrap().offer.paths.clone()
        } else {
            Vec::new()
        };
        combined.extend(paths.into_iter().filter(|path| path.is_absolute()));
        let mut unique = HashSet::new();
        combined.retain(|path| unique.insert(path.clone()));
        let previous_images = if same_destination {
            self.pending.as_ref().unwrap().offer.clipboard_images.len()
        } else {
            0
        };
        let attachment_count =
            combined.len() + previous_images + usize::from(clipboard_image.is_some());
        if attachment_count == 0 {
            return Err(tr!(choose_regular_files_in_the_file_manager).into());
        }
        if attachment_count > crate::chat::attachments::MAX_ATTACHMENTS {
            return Err(tr!(
                you_can_send_up_to_files_in_one_message,
                crate::chat::attachments::MAX_ATTACHMENTS
            ));
        }
        if !same_destination {
            self.pending = Some(PendingFiles {
                room_id: room_id.into(),
                room_name: format!("{room_name} / #{}", channel_label(channel)),
                offer: AttachmentOffer {
                    channel,
                    paths: Vec::new(),
                    clipboard_images: Vec::new(),
                    caption: String::new(),
                },
            });
        }
        let pending = self.pending.as_mut().unwrap();
        pending.offer.paths = combined;
        pending.offer.clipboard_images.extend(clipboard_image);
        Ok(())
    }

    pub fn receive(
        &mut self,
        context: &egui::Context,
        room: Option<(&str, &str, crate::chat::channels::TextChannel)>,
    ) -> Option<String> {
        let mut status = None;
        if self.pending.as_ref().is_some_and(|pending| {
            room.is_none_or(|(room_id, _, channel)| {
                pending.room_id != room_id || pending.channel() != channel
            })
        }) {
            self.pending = None;
            status = Some(tr!(the_room_or_channel_changed_sending_selected_files_was).into());
        }
        let dropped = context.input(|input| input.raw.dropped_files.clone());
        if dropped.is_empty() {
            return status;
        }
        let Some((room_id, room_name, channel)) = room else {
            return Some(tr!(open_a_room_before_sending_files).into());
        };
        let paths: Vec<_> = dropped
            .iter()
            .map(|file| file.path())
            .filter(|path| path.is_absolute())
            .map(|path| path.to_path_buf())
            .collect();
        if paths.is_empty() {
            return Some(tr!(drag_regular_files_from_your_file_manager).into());
        }
        if let Err(error) = self.select(paths, (room_id, room_name, channel)) {
            return Some(error);
        }
        status
    }

    pub fn show(&mut self, context: &egui::Context, room_open: bool) -> Option<PendingFiles> {
        if context.input(|input| !input.raw.hovered_files.is_empty()) {
            egui::Area::new(egui::Id::new("file_drop_hint"))
                .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
                .order(egui::Order::Tooltip)
                .interactable(false)
                .show(context, |interface| {
                    egui::Frame::popup(interface.style()).inner_margin(24).show(
                        interface,
                        |interface| {
                            interface.label(
                                RichText::new(if room_open {
                                    tr!(drop_files_to_select_them_for_sending)
                                } else {
                                    tr!(open_a_room_first)
                                })
                                .size(20.0)
                                .color(Color32::WHITE),
                            );
                        },
                    );
                });
        }
        let pending = self.pending.as_mut()?;
        let mut open = true;
        let mut send = false;
        let mut cancel = context.input(|input| input.key_pressed(egui::Key::Escape));
        crate::ui::dialog::window(context, tr!(send_files))
            .id(egui::Id::new("send_dropped_files"))
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(450.0)
            .collapsible(false)
            .resizable(true)
            .show(context, |interface| {
                interface.label(tr!(room_3, pending.room_name));
                interface.label(tr!(files_3, pending.offer.count()));
                let mut remove = None;
                egui::ScrollArea::vertical()
                    .max_height((context.content_rect().height() - 460.0).clamp(48.0, 240.0))
                    .min_scrolled_height(0.0)
                    .show(interface, |interface| {
                        for (index, path) in pending.offer.paths.iter().enumerate() {
                            interface.allocate_ui_with_layout(
                                egui::vec2(
                                    interface.available_width(),
                                    interface.spacing().interact_size.y,
                                ),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |interface| {
                                    if interface.small_button(tr!(remove)).clicked() {
                                        remove = Some(index);
                                    }
                                    interface
                                        .add(
                                            egui::Label::new(
                                                path.file_name()
                                                    .unwrap_or(path.as_os_str())
                                                    .to_string_lossy(),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(path.display().to_string());
                                },
                            );
                        }
                        for index in 0..pending.offer.clipboard_images.len() {
                            interface.horizontal(|interface| {
                                interface.label(tr!(clipboard_image, index + 1));
                                if interface.small_button(tr!(remove)).clicked() {
                                    remove = Some(pending.offer.paths.len() + index);
                                }
                            });
                        }
                    });
                if let Some(index) = remove {
                    if index < pending.offer.paths.len() {
                        pending.offer.paths.remove(index);
                    } else {
                        pending
                            .offer
                            .clipboard_images
                            .remove(index - pending.offer.paths.len());
                    }
                }
                interface.label(tr!(all_files_will_be_sent_in_one_message_select));
                let width = interface.available_width();
                let editor = egui::TextEdit::multiline(&mut pending.offer.caption)
                    .hint_text(tr!(add_a_message_to_the_files))
                    .desired_rows(3)
                    .desired_width(width);
                crate::ui::controls::bounded_editor(
                    interface,
                    "file_caption_scroll",
                    width,
                    90.0,
                    editor,
                );
                let caption_valid =
                    pending.offer.caption.len() <= crate::chat::MAX_CHAT_MESSAGE_BYTES;
                if !caption_valid {
                    interface.colored_label(egui::Color32::LIGHT_RED, tr!(caption_too_long));
                }
                interface.horizontal(|interface| {
                    send = interface
                        .add_enabled(
                            caption_valid && pending.offer.count() != 0,
                            egui::Button::new(tr!(send)),
                        )
                        .clicked();
                    cancel |= interface.button(tr!(cancel)).clicked();
                });
            });
        if cancel || !open {
            self.pending = None;
        } else if send {
            return self.pending.take();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::networking::room::RoomAttachmentOutbox;

    fn absolute_fixture(filename: impl AsRef<std::path::Path>) -> PathBuf {
        std::env::temp_dir()
            .join("campfire-file-drop")
            .join(filename)
    }

    #[test]
    fn confirmation_renders_all_files_and_one_click_queues_the_caption_once() {
        let context = egui::Context::default();
        crate::ui::theme::apply_theme(&context);
        let mut files = FileDrop::default();
        files
            .select(
                vec![
                    absolute_fixture("Первый.txt"),
                    absolute_fixture("Второй.png"),
                ],
                ("room", "Комната", crate::chat::channels::TextChannel::Media),
            )
            .unwrap();
        files.pending.as_mut().unwrap().offer.caption = "Общая подпись".into();
        let mut selected = None;
        let mut draw = |events| {
            let mut output = context.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |interface| {
                    if let Some(pending) = files.show(interface.ctx(), true) {
                        selected = Some(pending);
                    }
                },
            );
            let mut rendered = String::new();
            let mut send = None;
            for shape in &output.shapes {
                if let egui::Shape::Text(text) = &shape.shape {
                    rendered.push_str(&text.galley.job.text);
                    rendered.push('\n');
                    if text.galley.job.text == "Отправить" {
                        send = Some(text.pos + text.galley.size() * 0.5);
                    }
                }
            }
            output.textures_delta.clear();
            (rendered, send)
        };
        draw(Vec::new());
        draw(Vec::new());
        let (rendered, send) = draw(Vec::new());
        assert!(
            rendered.contains("Первый.txt")
                && rendered.contains("Второй.png")
                && rendered.contains("Общая подпись"),
            "{rendered}"
        );
        let position = send.expect("Confirmation button must be visible");
        for pressed in [true, false] {
            draw(vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
        let pending = selected.expect("One click must confirm the complete message");
        let (commands, mut receiver) = tokio::sync::mpsc::channel(1);
        assert_eq!(pending.enqueue(&RoomAttachmentOutbox(&commands)).0, 2);
        assert!(
            matches!(receiver.try_recv().unwrap(), crate::networking::room::Command::OfferFiles { paths, text, channel, .. } if paths.len() == 2 && text == "Общая подпись" && channel == crate::chat::channels::TextChannel::Media)
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn selection_merges_without_duplicates_and_overflow_keeps_the_pending_caption() {
        let mut files = FileDrop::default();
        let room = ("room", "Room", crate::chat::channels::TextChannel::Media);
        files
            .select(vec![absolute_fixture("one.txt")], room)
            .unwrap();
        files.pending.as_mut().unwrap().offer.caption = "Подпись".into();
        files
            .select(
                vec![absolute_fixture("one.txt"), absolute_fixture("two.txt")],
                room,
            )
            .unwrap();
        assert_eq!(files.pending.as_ref().unwrap().offer.paths.len(), 2);
        let overflow = (0..crate::chat::attachments::MAX_ATTACHMENTS)
            .map(|index| absolute_fixture(format!("extra-{index}")))
            .collect();
        assert!(files.select(overflow, room).is_err());
        let pending = files.pending.as_ref().unwrap();
        assert_eq!(pending.offer.paths.len(), 2);
        assert_eq!(pending.offer.caption, "Подпись");
        let (commands, mut receiver) = tokio::sync::mpsc::channel(1);
        files
            .pending
            .take()
            .unwrap()
            .enqueue(&RoomAttachmentOutbox(&commands));
        assert!(
            matches!(receiver.try_recv().unwrap(), crate::networking::room::Command::OfferFiles { paths, channel, text, .. } if paths.len() == 2 && channel == room.2 && text == "Подпись")
        );
    }

    #[derive(Debug)]
    struct TestDroppedFile(PathBuf);
    impl egui::DroppedFile for TestDroppedFile {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            Err("The drop preview must not read file contents".into())
        }
    }

    #[test]
    fn changing_rooms_discards_the_previous_destination_before_another_drop() {
        let context = egui::Context::default();
        let mut files = FileDrop::default();
        let mut output = context.run_ui(
            egui::RawInput {
                dropped_files: vec![std::sync::Arc::new(TestDroppedFile(absolute_fixture(
                    "first.txt",
                )))],
                ..Default::default()
            },
            |interface| {
                files.receive(
                    interface.ctx(),
                    Some(("first-room", "First", Default::default())),
                );
            },
        );
        output.textures_delta.clear();
        assert_eq!(files.pending.as_ref().unwrap().room_id, "first-room");
        let mut cancelled = false;
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            cancelled |= files
                .receive(
                    interface.ctx(),
                    Some(("second-room", "Second", Default::default())),
                )
                .is_some();
        });
        output.textures_delta.clear();
        assert!(cancelled);
        assert!(files.pending.is_none());
    }

    #[test]
    fn a_full_queue_keeps_the_whole_message_for_a_single_retry() {
        let (commands, mut receiver) = tokio::sync::mpsc::channel(1);
        commands
            .try_send(crate::networking::room::Command::Stop)
            .unwrap();
        let pending = PendingFiles {
            room_id: "room".into(),
            room_name: "Room".into(),
            offer: AttachmentOffer {
                channel: Default::default(),
                paths: vec!["first.txt".into(), "second.txt".into()],
                clipboard_images: Vec::new(),
                caption: "Together".into(),
            },
        };
        let (queued, pending) = pending.enqueue(&RoomAttachmentOutbox(&commands));
        assert_eq!(queued, 0);
        assert!(matches!(
            receiver.try_recv().unwrap(),
            crate::networking::room::Command::Stop
        ));
        let (queued, pending) = pending.unwrap().enqueue(&RoomAttachmentOutbox(&commands));
        assert_eq!(queued, 2);
        assert!(pending.is_none());
        assert!(
            matches!(receiver.try_recv().unwrap(), crate::networking::room::Command::OfferFiles { paths, text, .. } if paths.len() == 2 && text == "Together")
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn changing_channel_cancels_unconfirmed_files_in_the_same_room() {
        let context = egui::Context::default();
        let mut files = FileDrop {
            pending: Some(PendingFiles {
                room_id: "room".into(),
                room_name: "Room / Games".into(),
                offer: AttachmentOffer {
                    channel: crate::chat::channels::TextChannel::Games,
                    paths: vec!["synthetic.txt".into()],
                    clipboard_images: Vec::new(),
                    caption: String::new(),
                },
            }),
        };
        let mut output = context.run_ui(egui::RawInput::default(), |interface| {
            assert!(
                files
                    .receive(
                        interface.ctx(),
                        Some(("room", "Room", crate::chat::channels::TextChannel::Media))
                    )
                    .is_some()
            );
        });
        output.textures_delta.clear();
        assert!(files.pending.is_none());
    }
}
