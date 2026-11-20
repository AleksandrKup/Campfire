use bytes::Bytes;
use tokio::sync::mpsc;

pub(crate) trait AudioPacketSender: Send + 'static {
    fn try_send_packet(&self, packet: Bytes) -> bool;
}

impl AudioPacketSender for mpsc::Sender<Bytes> {
    fn try_send_packet(&self, packet: Bytes) -> bool {
        self.try_send(packet).is_ok()
    }
}
