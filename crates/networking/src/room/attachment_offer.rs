use super::Command;
use campfire_application::chat::attachment_offer::{AttachmentOffer, AttachmentOutbox};
use tokio::sync::mpsc;

pub(crate) struct RoomAttachmentOutbox<'room>(pub(crate) &'room mpsc::Sender<Command>);

impl AttachmentOutbox for RoomAttachmentOutbox<'_> {
    fn try_offer(&self, offer: AttachmentOffer) -> Result<(), AttachmentOffer> {
        let Ok(slot) = self.0.try_reserve() else {
            return Err(offer);
        };
        slot.send(Command::OfferFiles {
            paths: offer.paths,
            clipboard_images: offer.clipboard_images,
            channel: offer.channel,
            text: offer.caption,
        });
        Ok(())
    }
}
