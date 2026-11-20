use eframe::egui::{self, Align2, Color32, RichText};
use std::{collections::HashSet, path::PathBuf};

pub struct PendingFiles {
    pub channel: crate::chat::channels::TextChannel,
    pub room_id: String,
    room_name: String,
    paths: Vec<PathBuf>,
}

impl PendingFiles {
    /// Keep everything that did not enter the bounded network queue available
    /// for an explicit retry. Already queued files must not be sent twice.
    pub fn enqueue(
        mut self,
        commands: &tokio::sync::mpsc::Sender<crate::networking::room::Command>,
    ) -> (usize, Option<Self>) {
        let mut queued = 0;
        for path in &self.paths {
            if commands
                .try_send(crate::networking::room::Command::Offer {
                    path: path.clone(),
                    channel: self.channel,
                })
                .is_err()
            {
                break;
            }
            queued += 1;
        }
        self.paths.drain(..queued);
        (queued, (!self.paths.is_empty()).then_some(self))
    }
}

#[derive(Default)]
pub struct FileDrop {
    pub pending: Option<PendingFiles>,
}

impl FileDrop {
    pub fn receive(
        &mut self,
        context: &egui::Context,
        room: Option<(&str, &str, crate::chat::channels::TextChannel)>,
    ) -> Option<String> {
        let mut status = None;
        if self.pending.as_ref().is_some_and(|pending| {
            room.is_none_or(|(room_id, _, channel)| {
                pending.room_id != room_id || pending.channel != channel
            })
        }) {
            self.pending = None;
            status =
                Some("Комната или канал изменились. Отправка выбранных файлов отменена".into());
        }
        let dropped = context.input(|input| input.raw.dropped_files.clone());
        if dropped.is_empty() {
            return status;
        }
        let Some((room_id, room_name, channel)) = room else {
            return Some("Сначала откройте комнату для отправки файлов".into());
        };
        let paths: Vec<_> = dropped
            .iter()
            .map(|file| file.path())
            .filter(|path| path.is_absolute())
            .map(|path| path.to_path_buf())
            .collect();
        if paths.is_empty() {
            return Some("Перетащите обычные файлы из Проводника".into());
        }
        let pending = self.pending.get_or_insert_with(|| PendingFiles {
            channel,
            room_id: room_id.into(),
            room_name: format!("{room_name} / #{}", channel.label()),
            paths: Vec::new(),
        });
        pending.paths.extend(paths);
        let mut unique = HashSet::new();
        pending.paths.retain(|path| unique.insert(path.clone()));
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
                                    "Отпустите файлы, чтобы выбрать их для отправки"
                                } else {
                                    "Сначала откройте комнату"
                                })
                                .size(20.0)
                                .color(Color32::WHITE),
                            );
                        },
                    );
                });
        }
        let pending = self.pending.as_ref()?;
        let mut open = true;
        let mut send = false;
        let mut cancel = context.input(|input| input.key_pressed(egui::Key::Escape));
        egui::Window::new("Отправка файлов")
            .open(&mut open)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .default_width(450.0)
            .collapsible(false)
            .resizable(true)
            .show(context, |interface| {
                interface.label(format!("Комната: {}", pending.room_name));
                interface.label(format!("Файлов: {}", pending.paths.len()));
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show(interface, |interface| {
                        for path in &pending.paths {
                            interface.label(
                                path.file_name()
                                    .unwrap_or(path.as_os_str())
                                    .to_string_lossy(),
                            );
                        }
                    });
                interface.label("Каждый файл будет отдельным вложением. Папки не поддерживаются.");
                interface.horizontal(|interface| {
                    send = interface.button("Отправить").clicked();
                    cancel |= interface.button("Отмена").clicked();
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
                dropped_files: vec![std::sync::Arc::new(TestDroppedFile(
                    "C:/fixture/first.txt".into(),
                ))],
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
    fn a_full_queue_retains_only_unsent_files_for_retry() {
        let (commands, mut receiver) = tokio::sync::mpsc::channel(1);
        let pending = PendingFiles {
            channel: crate::chat::channels::TextChannel::General,
            room_id: "room".into(),
            room_name: "Room".into(),
            paths: vec!["first.txt".into(), "second.txt".into()],
        };
        let (queued, pending) = pending.enqueue(&commands);
        assert_eq!(queued, 1);
        assert!(
            matches!(receiver.try_recv().unwrap(), crate::networking::room::Command::Offer { path, .. } if path == std::path::Path::new("first.txt"))
        );
        let (queued, pending) = pending.unwrap().enqueue(&commands);
        assert_eq!(queued, 1);
        assert!(pending.is_none());
        assert!(
            matches!(receiver.try_recv().unwrap(), crate::networking::room::Command::Offer { path, .. } if path == std::path::Path::new("second.txt"))
        );
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn changing_channel_cancels_unconfirmed_files_in_the_same_room() {
        let context = egui::Context::default();
        let mut files = FileDrop {
            pending: Some(PendingFiles {
                channel: crate::chat::channels::TextChannel::Games,
                room_id: "room".into(),
                room_name: "Room / Games".into(),
                paths: vec!["synthetic.txt".into()],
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
