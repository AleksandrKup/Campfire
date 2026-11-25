use super::{
    EncodedVideoPacket, KEYFRAME_REQUEST, KEYFRAME_REQUEST_INTERVAL, MAX_VIDEO_PACKET_BYTES,
};
use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream};
use std::{
    future::{Future, pending},
    pin::Pin,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::io::AsyncReadExt;

const VIDEO_READ_TIMEOUT: Duration = Duration::from_millis(750);

type PacketRead = Pin<Box<dyn Future<Output = Option<(RecvStream, Bytes, bool)>> + Send>>;
type VideoSubscription = Arc<dyn Fn() -> bool + Send + Sync>;

struct GopRead {
    index: u64,
    packet: PacketRead,
}

impl GopRead {
    fn new(mut stream: RecvStream, subscribed: VideoSubscription) -> Self {
        let index = stream.id().index();
        let packet = Box::pin(async move {
            let Ok(Ok(bytes)) =
                tokio::time::timeout(VIDEO_READ_TIMEOUT, read_packet(&mut stream, &*subscribed))
                    .await
            else {
                return None;
            };
            let frame = EncodedVideoPacket::parse(bytes.clone()).ok()?;
            Some((stream, bytes, frame.keyframe))
        });
        Self { index, packet }
    }

    async fn next(read: &mut Option<Self>) -> Option<(RecvStream, Bytes, bool)> {
        match read {
            Some(read) => read.packet.as_mut().await,
            None => pending().await,
        }
    }
}

/// Deliver a watched stream in GOP order. The callback signals a keyframe request.
pub fn receive(
    connection: Connection,
    peer: String,
    subscribed: impl Fn(&str) -> bool + Send + Sync + 'static,
    deliver: impl Fn(&str, Bytes) -> bool + Send + Sync + 'static,
) {
    tokio::spawn(async move {
        let subscribed: VideoSubscription = {
            let peer = peer.clone();
            Arc::new(move || subscribed(&peer))
        };
        let mut active = None;
        let mut candidate: Option<GopRead> = None;
        let mut latest_index = None;
        let mut last_request: Option<Instant> = None;
        let mut deliver = |bytes| {
            if !deliver(&peer, bytes) {
                return;
            }
            let now = Instant::now();
            if last_request.is_none_or(|last| now.duration_since(last) >= KEYFRAME_REQUEST_INTERVAL)
            {
                last_request = Some(now);
                let _ = connection.send_datagram(Bytes::from_static(KEYFRAME_REQUEST));
            }
        };
        loop {
            tokio::select! {
                biased;
                // Drain complete packets in the current GOP in order. A partial
                // read stays pinned while we check the first packet of its successor.
                packet = GopRead::next(&mut active) => {
                    active = packet.map(|(stream, bytes, _)| {
                        deliver(bytes);
                        GopRead::new(stream, subscribed.clone())
                    });
                }
                first = GopRead::next(&mut candidate) => {
                    candidate = None;
                    if let Some((stream, bytes, true)) = first {
                        latest_index = Some(stream.id().index());
                        deliver(bytes);
                        // Closing the old read discards its partial packet and
                        // prevents late frames from re-entering playback.
                        active = Some(GopRead::new(stream, subscribed.clone()));
                    }
                }
                stream = connection.accept_uni() => {
                    let Ok(stream) = stream else { break; };
                    if !subscribed() {
                        continue;
                    }
                    let index = stream.id().index();
                    if latest_index.is_none_or(|latest| index > latest)
                        && candidate.as_ref().is_none_or(|next| index > next.index)
                    {
                        candidate = Some(GopRead::new(stream, subscribed.clone()));
                    }
                }
            }
        }
    });
}

async fn read_packet(
    stream: &mut (impl tokio::io::AsyncRead + Unpin),
    subscribed: &(impl Fn() -> bool + ?Sized),
) -> anyhow::Result<Bytes> {
    anyhow::ensure!(subscribed(), "Нет подписки на трансляцию");
    let length = stream.read_u32().await? as usize;
    anyhow::ensure!(subscribed(), "Нет подписки на трансляцию");
    anyhow::ensure!(
        length <= MAX_VIDEO_PACKET_BYTES,
        "Видеопакет слишком большой"
    );
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(Bytes::from(bytes))
}

#[cfg(feature = "test-support")]
pub(super) mod test_support {
    use super::*;
    use std::{cell::Cell, io::Cursor};

    pub async fn an_unwatched_stream_does_not_read_a_video_payload() {
        let mut frame = Cursor::new([0, 0, 0, 3, 10, 20, 30]);
        assert!(read_packet(&mut frame, &|| false).await.is_err());
        assert_eq!(frame.position(), 0);

        let checks = Cell::new(0);
        assert!(
            read_packet(&mut frame, &|| {
                checks.set(checks.get() + 1);
                checks.get() == 1
            })
            .await
            .is_err()
        );
        assert_eq!(frame.position(), 4);
        frame.set_position(0);
        assert_eq!(
            read_packet(&mut frame, &|| true).await.unwrap(),
            &[10, 20, 30][..]
        );
    }
}
