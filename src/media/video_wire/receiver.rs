use super::{KEYFRAME_REQUEST, KEYFRAME_REQUEST_INTERVAL};
use crate::media::video::{EncodedVideoPacket, MAX_VIDEO_PACKET_BYTES};
use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream};
use std::{
    future::{Future, pending},
    pin::Pin,
    time::{Duration, Instant},
};
use tokio::io::AsyncReadExt;

const VIDEO_READ_TIMEOUT: Duration = Duration::from_millis(750);

type PacketRead = Pin<Box<dyn Future<Output = Option<(RecvStream, Bytes, bool)>> + Send>>;

struct GopRead {
    index: u64,
    packet: PacketRead,
}

impl GopRead {
    fn new(mut stream: RecvStream) -> Self {
        let index = stream.id().index();
        let packet = Box::pin(async move {
            let Ok(Ok(bytes)) =
                tokio::time::timeout(VIDEO_READ_TIMEOUT, read_packet(&mut stream)).await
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

pub fn receive(
    connection: Connection,
    peer: String,
    deliver: impl Fn(&str, Bytes) -> bool + Send + Sync + 'static,
) {
    tokio::spawn(async move {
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
                        GopRead::new(stream)
                    });
                }
                first = GopRead::next(&mut candidate) => {
                    candidate = None;
                    if let Some((stream, bytes, true)) = first {
                        latest_index = Some(stream.id().index());
                        deliver(bytes);
                        // Closing the old read discards its partial packet and
                        // prevents late frames from re-entering playback.
                        active = Some(GopRead::new(stream));
                    }
                }
                stream = connection.accept_uni() => {
                    let Ok(stream) = stream else { break; };
                    let index = stream.id().index();
                    if latest_index.is_none_or(|latest| index > latest)
                        && candidate.as_ref().is_none_or(|next| index > next.index)
                    {
                        candidate = Some(GopRead::new(stream));
                    }
                }
            }
        }
    });
}

async fn read_packet(stream: &mut RecvStream) -> anyhow::Result<Bytes> {
    let length = stream.read_u32().await? as usize;
    anyhow::ensure!(
        length <= MAX_VIDEO_PACKET_BYTES,
        "Видеопакет слишком большой"
    );
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(Bytes::from(bytes))
}
