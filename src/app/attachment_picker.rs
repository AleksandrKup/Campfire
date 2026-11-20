use super::Campfire;
use crate::{chat::channels::TextChannel, networking::room::Command};
use eframe::egui;
use std::{path::PathBuf, sync::mpsc};

#[derive(Default)]
pub(super) struct AttachmentPicker {
    pending: Option<PendingPicker>,
}
struct PendingPicker {
    room_id: String,
    channel: TextChannel,
    commands: tokio::sync::mpsc::WeakSender<Command>,
    receiver: mpsc::Receiver<Option<Vec<PathBuf>>>,
    invalidated: bool,
}
impl AttachmentPicker {
    fn start(
        &mut self,
        room_id: &str,
        channel: TextChannel,
        commands: &tokio::sync::mpsc::Sender<Command>,
        context: egui::Context,
        pick: impl FnOnce() -> Option<Vec<PathBuf>> + Send + 'static,
    ) -> std::io::Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("attachment-picker".into())
            .spawn(move || {
                let result = pick();
                let _ = sender.send(result);
                context.request_repaint();
            })?;
        self.pending = Some(PendingPicker {
            room_id: room_id.into(),
            channel,
            commands: commands.downgrade(),
            receiver,
            invalidated: false,
        });
        Ok(())
    }
    fn poll(
        &mut self,
        destination: Option<(&str, TextChannel, &tokio::sync::mpsc::Sender<Command>)>,
    ) -> Result<Option<Vec<PathBuf>>, &'static str> {
        let Some(pending) = self.pending.as_mut() else {
            return Ok(None);
        };
        pending.invalidated |= destination.is_none_or(|(room_id, channel, commands)| {
            room_id != pending.room_id
                || channel != pending.channel
                || pending
                    .commands
                    .upgrade()
                    .is_none_or(|original| !commands.same_channel(&original))
        });
        match pending.receiver.try_recv() {
            Ok(paths) => {
                let invalidated = pending.invalidated;
                self.pending = None;
                if invalidated && paths.is_some() {
                    Err("Комната или канал изменились. Выбранные файлы не будут отправлены")
                } else {
                    Ok(paths)
                }
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                Err("Не удалось завершить выбор файлов")
            }
        }
    }
}
impl Campfire {
    pub(super) fn choose_attachments(&mut self, context: &egui::Context) -> anyhow::Result<()> {
        let room_id = self
            .room
            .id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Сначала войдите в комнату"))?;
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Комната отключена"))?;
        self.attachment_picker.start(
            room_id,
            self.chat.channel,
            &handle.commands,
            context.clone(),
            || {
                rfd::FileDialog::new()
                    .set_title("Выбрать файлы для сообщения")
                    .pick_files()
            },
        )?;
        Ok(())
    }
    pub(super) fn poll_attachment_picker(&mut self) {
        let destination = self
            .room
            .id
            .as_deref()
            .zip(self.room.handle.as_ref())
            .map(|(room_id, handle)| (room_id, self.chat.channel, &handle.commands));
        match self.attachment_picker.poll(destination) {
            Ok(Some(paths)) => {
                if let Some(room_id) = &self.room.id
                    && let Err(error) = self
                        .file_drop
                        .select(paths, (room_id, &self.room.name, self.chat.channel))
                {
                    self.status = error;
                }
            }
            Ok(None) => {}
            Err(error) => self.status = error.into(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn waiting_picker_keeps_polling_free_and_rejects_an_abandoned_destination() {
        let context = egui::Context::default();
        let (commands, _receiver) = tokio::sync::mpsc::channel(1);
        let (release, waiting) = mpsc::channel();
        let mut picker = AttachmentPicker::default();
        picker
            .start(
                "room",
                TextChannel::General,
                &commands,
                context.clone(),
                move || {
                    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
                    Some(vec!["C:/synthetic/file.txt".into()])
                },
            )
            .unwrap();
        picker
            .start("room", TextChannel::General, &commands, context, || {
                panic!("duplicate picker")
            })
            .unwrap();
        for _ in 0..100 {
            assert!(
                picker
                    .poll(Some(("room", TextChannel::General, &commands)))
                    .unwrap()
                    .is_none()
            );
        }
        assert!(
            picker
                .poll(Some(("room", TextChannel::Games, &commands)))
                .unwrap()
                .is_none()
        );
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while picker
            .poll(Some(("room", TextChannel::General, &commands)))
            .is_ok()
        {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(picker.pending.is_none());
    }
    #[test]
    fn reconnecting_the_same_room_invalidates_old_results_and_closing_does_not_join_the_worker() {
        let (commands, _receiver) = tokio::sync::mpsc::channel(1);
        let (replacement, _replacement_receiver) = tokio::sync::mpsc::channel(1);
        let (release, waiting) = mpsc::channel();
        let mut picker = AttachmentPicker::default();
        picker
            .start(
                "room",
                TextChannel::General,
                &commands,
                egui::Context::default(),
                move || {
                    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
                    None
                },
            )
            .unwrap();
        picker
            .poll(Some(("room", TextChannel::General, &replacement)))
            .unwrap();
        assert!(picker.pending.as_ref().unwrap().invalidated);
        drop(picker);
        release.send(()).unwrap();
    }
    #[test]
    fn completion_and_cancel_preserve_the_original_destination_without_reading_files() {
        let (commands, _receiver) = tokio::sync::mpsc::channel(1);
        let mut picker = AttachmentPicker::default();
        for result in [
            Some(vec![
                PathBuf::from("C:/synthetic/first.txt"),
                PathBuf::from("C:/synthetic/second.txt"),
            ]),
            None,
        ] {
            let expected = result.clone();
            picker
                .start(
                    "room",
                    TextChannel::Games,
                    &commands,
                    egui::Context::default(),
                    move || result,
                )
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let received = picker
                    .poll(Some(("room", TextChannel::Games, &commands)))
                    .unwrap();
                if picker.pending.is_none() {
                    assert_eq!(received, expected);
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(
                picker
                    .poll(Some(("room", TextChannel::Games, &commands)))
                    .unwrap()
                    .is_none()
            );
        }
    }
}
