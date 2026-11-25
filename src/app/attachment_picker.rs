use super::Campfire;
use crate::localization::tr;
use crate::{chat::channels::TextChannel, networking::room::Command};
use eframe::egui;
use std::{path::PathBuf, sync::mpsc};

#[derive(Clone, Debug, PartialEq, Eq)]
enum PickedAttachment {
    Files(Vec<PathBuf>),
    #[cfg(windows)]
    Image(std::sync::Arc<[u8]>),
}

#[derive(Default)]
pub(super) struct AttachmentPicker {
    pending: Option<PendingPicker>,
}
struct PendingPicker {
    room_id: String,
    channel: TextChannel,
    commands: tokio::sync::mpsc::WeakSender<Command>,
    receiver: mpsc::Receiver<anyhow::Result<Option<PickedAttachment>>>,
    invalidated: bool,
}
impl AttachmentPicker {
    fn start(
        &mut self,
        room_id: &str,
        channel: TextChannel,
        commands: &tokio::sync::mpsc::Sender<Command>,
        context: egui::Context,
        pick: impl FnOnce() -> anyhow::Result<Option<PickedAttachment>> + Send + 'static,
    ) -> std::io::Result<()> {
        if self.pending.is_some() {
            return Ok(());
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let language = crate::localization::selected_language();
        std::thread::Builder::new()
            .name("attachment-picker".into())
            .spawn(move || {
                crate::localization::select(language.code);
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
    ) -> anyhow::Result<Option<PickedAttachment>> {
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
                let paths = paths?;
                if invalidated && paths.is_some() {
                    anyhow::bail!(tr!(
                        the_room_or_channel_changed_sending_attachments_was_canceled
                    ));
                } else {
                    Ok(paths)
                }
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                anyhow::bail!(tr!(could_not_prepare_attachment))
            }
        }
    }
}
impl Campfire {
    pub(super) fn choose_attachments(&mut self, context: &egui::Context) -> anyhow::Result<()> {
        self.start_attachment_picker(context, || {
            Ok(rfd::FileDialog::new()
                .set_title(tr!(choose_files_to_attach))
                .pick_files()
                .map(PickedAttachment::Files))
        })
    }

    #[cfg(windows)]
    pub(super) fn paste_room_image(&mut self, context: &egui::Context) -> anyhow::Result<()> {
        self.start_attachment_picker(context, || {
            let mut clipboard = arboard::Clipboard::new()?;
            match clipboard.get_image() {
                Ok(image) => encode_clipboard_image(image)
                    .map(|encoded| Some(PickedAttachment::Image(encoded))),
                Err(arboard::Error::ContentNotAvailable) => Ok(None),
                Err(error) => Err(error.into()),
            }
        })
    }

    fn start_attachment_picker(
        &mut self,
        context: &egui::Context,
        pick: impl FnOnce() -> anyhow::Result<Option<PickedAttachment>> + Send + 'static,
    ) -> anyhow::Result<()> {
        let room_id = self
            .room
            .id
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!(tr!(join_a_room_first)))?;
        let handle = self
            .room
            .handle
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!(tr!(room_disconnected)))?;
        self.attachment_picker.start(
            room_id,
            self.chat.channel,
            &handle.commands,
            context.clone(),
            pick,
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
            Ok(Some(attachment)) => {
                if let Some(room_id) = &self.room.id {
                    let destination =
                        (room_id.as_str(), self.room.name.as_str(), self.chat.channel);
                    let result = match attachment {
                        PickedAttachment::Files(paths) => self.file_drop.select(paths, destination),
                        #[cfg(windows)]
                        PickedAttachment::Image(image) => {
                            self.file_drop.select_clipboard_image(image, destination)
                        }
                    };
                    if let Err(error) = result {
                        self.status = error;
                    }
                }
            }
            Ok(None) => {}
            Err(error) => self.status = error.to_string(),
        }
    }
}

#[cfg(windows)]
fn encode_clipboard_image(image: arboard::ImageData<'_>) -> anyhow::Result<std::sync::Arc<[u8]>> {
    use image::ImageEncoder;
    const MAX_PIXELS: usize = 4096 * 4096;
    let pixels = image
        .width
        .checked_mul(image.height)
        .filter(|pixels| (1..=MAX_PIXELS).contains(pixels))
        .ok_or_else(|| anyhow::anyhow!(tr!(the_clipboard_image_is_larger_than_16_megapixels)))?;
    anyhow::ensure!(
        image.bytes.len() == pixels * 4,
        tr!(invalid_clipboard_image)
    );
    let mut encoded = Vec::new();
    image::codecs::png::PngEncoder::new(&mut encoded).write_image(
        &image.bytes,
        image.width as u32,
        image.height as u32,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(encoded.into())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[cfg(windows)]
    #[test]
    fn clipboard_rgba_round_trips_through_png_without_a_source_file() -> anyhow::Result<()> {
        let rgba = [1, 2, 3, 255, 8, 5, 3, 150];
        let encoded = encode_clipboard_image(arboard::ImageData {
            width: 2,
            height: 1,
            bytes: std::borrow::Cow::Borrowed(&rgba),
        })?;
        let decoded =
            image::load_from_memory_with_format(&encoded, image::ImageFormat::Png)?.into_rgba8();
        assert_eq!(decoded.dimensions(), (2, 1));
        assert_eq!(decoded.as_raw(), &rgba);
        Ok(())
    }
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
                    Ok(Some(PickedAttachment::Files(vec![
                        "C:/synthetic/file.txt".into(),
                    ])))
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
                    Ok(None)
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
            Some(PickedAttachment::Files(vec![
                PathBuf::from("C:/synthetic/first.txt"),
                PathBuf::from("C:/synthetic/second.txt"),
            ])),
            None,
        ] {
            let expected = result.clone();
            picker
                .start(
                    "room",
                    TextChannel::Games,
                    &commands,
                    egui::Context::default(),
                    move || Ok(result),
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
