//! Ordered QUIC delivery and congestion feedback for encoded screen video.

use bytes::Bytes;
use iroh::endpoint::{Connection, PathId, PathStats, SendStream};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{io::AsyncWriteExt, sync::broadcast};

mod egress;
mod packet;
mod receiver;

pub use egress::{VideoEgressFeedback, VideoSendPressure};
use egress::{VideoPathDelay, VideoPathLoss};
pub use packet::{
    EncodedVideoPacket, MAX_VIDEO_PACKET_BYTES, VideoCodec, is_keyframe, validate_dimensions,
};
pub use receiver::receive;

const VIDEO_SEND_TIMEOUT: Duration = Duration::from_millis(250);
pub(crate) const KEYFRAME_REQUEST: &[u8] = b"CFK1";
pub(crate) const KEYFRAME_REQUEST_INTERVAL: Duration = Duration::from_millis(200);

fn selected_path_stats(connection: &Connection) -> Option<(PathId, PathStats)> {
    let paths = connection.paths();
    let path = paths.iter().find(|path| path.is_selected())?;
    Some((path.id(), path.stats()))
}

/// Send each GOP over one ordered QUIC stream and resume at an IDR after lag.
/// An encoded packet and the lifetime of the local source that produced it.
/// Only bytes cross the network. The flag is shared by the capture queue
/// and the per-subscriber queues while a source is being replaced.
#[derive(Clone, Debug)]
pub struct CapturedVideo {
    pub bytes: Bytes,
    stopped: tokio::sync::watch::Receiver<bool>,
}

impl CapturedVideo {
    pub fn new(bytes: Bytes, stopped: tokio::sync::watch::Receiver<bool>) -> Self {
        Self { bytes, stopped }
    }

    pub(crate) fn active(&self) -> bool {
        !*self.stopped.borrow()
    }
}

#[cfg(feature = "test-support")]
impl From<Bytes> for CapturedVideo {
    fn from(bytes: Bytes) -> Self {
        Self::new(bytes, tokio::sync::watch::channel(false).1)
    }
}

pub fn send_stream<Packet>(
    connection: Connection,
    mut packets: broadcast::Receiver<Packet>,
    pressure: Arc<VideoSendPressure>,
) -> tokio::task::AbortHandle
where
    Packet: Clone + Into<CapturedVideo> + Send + 'static,
{
    tokio::spawn(async move {
        let mut active = VideoGroup(None);
        let mut delay = VideoPathDelay::default();
        let mut loss = VideoPathLoss::default();
        let mut selected_path = None;
        loop {
            let frame = tokio::select! {
                _ = connection.closed() => break,
                packet = packets.recv() => match packet {
                    Ok(frame) => frame.into(),
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        pressure.record();
                        pressure.request_keyframe(Instant::now());
                        active.reset();
                        continue;
                    }
                    Err(_) => break,
                },
            };
            if !frame.active() {
                active.reset();
                continue;
            }
            let bytes = &frame.bytes;
            let Ok(packet) = EncodedVideoPacket::parse(frame.bytes.clone()) else {
                active.reset();
                continue;
            };
            if packet.keyframe {
                if let Some(mut old) = active.0.take() {
                    let _ = old.finish();
                }
                active.0 =
                    match tokio::time::timeout(VIDEO_SEND_TIMEOUT, connection.open_uni()).await {
                        Ok(Ok(stream)) => Some(stream),
                        Ok(Err(_)) => break,
                        Err(_) => {
                            pressure.record();
                            pressure.request_keyframe(Instant::now());
                            continue;
                        }
                    };
                if let Some(send_stream) = &active.0 {
                    let _ = send_stream.set_priority(5);
                }
            }
            if packet.keyframe && !frame.active() {
                active.reset();
                continue;
            }
            let Some(send_stream) = &mut active.0 else {
                continue;
            };
            let now = Instant::now();
            if delay.needs_sample(now)
                && let Some((path, statistics)) = selected_path_stats(&connection)
            {
                if selected_path != Some(path) {
                    delay = VideoPathDelay::default();
                    loss = VideoPathLoss::default();
                    selected_path = Some(path);
                }
                if delay.observe(now, statistics.rtt) {
                    pressure.record_delay();
                } else if delay.began_rising(now) {
                    pressure.record_queue_rise();
                }
                pressure.observe_path_rtt(now, statistics.rtt);
                pressure.observe_bandwidth(now, statistics.bandwidth_estimate);
                if loss.observe(now, statistics.sent_bytes, statistics.lost_bytes) {
                    pressure.record_loss();
                }
            }
            let result = tokio::time::timeout(VIDEO_SEND_TIMEOUT, async {
                send_stream.write_u32(bytes.len() as u32).await?;
                send_stream.write_all(bytes).await?;
                Ok::<(), anyhow::Error>(())
            })
            .await;
            if result.is_err() {
                pressure.record();
            }
            if !matches!(result, Ok(Ok(()))) {
                active.reset();
                pressure.request_keyframe(Instant::now());
            }
        }
    })
    .abort_handle()
}

// Aborting a viewer's task must discard a partially written group too.
struct VideoGroup(Option<SendStream>);

impl VideoGroup {
    fn reset(&mut self) {
        if let Some(mut stream) = self.0.take() {
            let _ = stream.reset(2u32.into());
        }
    }
}

impl Drop for VideoGroup {
    fn drop(&mut self) {
        self.reset();
    }
}

#[cfg(feature = "test-support")]
#[doc(hidden)]
pub mod test_support {
    pub use super::egress::test_support::*;
    pub use super::receiver::test_support::*;
    use super::*;
    use crate::room::loopback_endpoint_builder;
    use anyhow::Context;

    async fn video_pair() -> anyhow::Result<(iroh::Endpoint, iroh::Endpoint, Connection, Connection)>
    {
        const PROTOCOL: &[u8] = b"campfire/video-pressure-test";
        let host = loopback_endpoint_builder()?
            .alpns(vec![PROTOCOL.to_vec()])
            .bind()
            .await?;
        let guest = loopback_endpoint_builder()?.bind().await?;
        let accept = async {
            host.accept()
                .await
                .context("Loopback host closed")?
                .await
                .map_err(anyhow::Error::from)
        };
        let (accepted, connected) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(accept, guest.connect(host.addr(), PROTOCOL))
        })
        .await?;
        Ok((host, guest, accepted?, connected?))
    }

    fn frame(sequence: u64, keyframe: bool) -> Bytes {
        EncodedVideoPacket {
            codec: Default::default(),
            session: 1,
            sequence,
            timestamp: sequence * 16_667,
            width: 3840,
            height: 2160,
            keyframe,
            payload: Bytes::from_static(if keyframe {
                &[0, 0, 1, 0x65]
            } else {
                &[0, 0, 1, 0x41]
            }),
        }
        .pack()
        .unwrap()
    }

    async fn write_frame(stream: &mut SendStream, bytes: &Bytes) -> anyhow::Result<()> {
        stream.write_u32(bytes.len() as u32).await?;
        stream.write_all(bytes).await?;
        Ok(())
    }

    pub async fn a_valid_new_gop_overtakes_a_stalled_old_stream() -> anyhow::Result<()> {
        let (host, guest, receiver, sender) = video_pair().await?;
        let (delivered, mut inbox) = tokio::sync::mpsc::unbounded_channel();
        receive(
            receiver,
            "test".into(),
            |_| true,
            move |_, bytes| {
                let _ = delivered.send(bytes);
                false
            },
        );
        let mut old = sender.open_uni().await?;
        write_frame(&mut old, &frame(0, true)).await?;
        let received = |packet| EncodedVideoPacket::parse(packet).unwrap().sequence;
        assert_eq!(
            received(
                tokio::time::timeout(Duration::from_secs(2), inbox.recv())
                    .await?
                    .unwrap()
            ),
            0
        );

        // A candidate without an IDR must never displace the readable GOP.
        let mut invalid = sender.open_uni().await?;
        write_frame(&mut invalid, &frame(30, false)).await?;
        let _ = invalid.finish();
        write_frame(&mut old, &frame(1, false)).await?;
        assert_eq!(
            received(
                tokio::time::timeout(Duration::from_secs(2), inbox.recv())
                    .await?
                    .unwrap()
            ),
            1
        );

        let delayed = frame(2, false);
        old.write_u32(delayed.len() as u32).await?;
        old.write_all(&delayed[..8]).await?;
        let mut successor = sender.open_uni().await?;
        write_frame(&mut successor, &frame(60, true)).await?;
        write_frame(&mut successor, &frame(61, false)).await?;
        let (first, second) = tokio::time::timeout(Duration::from_millis(400), async {
            (inbox.recv().await.unwrap(), inbox.recv().await.unwrap())
        })
        .await
        .context("Ready GOP waited behind a partial old packet")?;
        assert_eq!((received(first), received(second)), (60, 61));
        let _ = old.write_all(&delayed[8..]).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(50), inbox.recv())
                .await
                .is_err()
        );
        let _ = successor.finish();
        tokio::join!(guest.close(), host.close());
        Ok(())
    }

    pub async fn video_writer_reports_pressure_when_its_queue_has_lagged() -> anyhow::Result<()> {
        let (host, guest, accepting_connection, connected) = video_pair().await?;
        let pressure = Arc::new(VideoSendPressure::default());
        let (packets, writer_queue) = broadcast::channel(1);
        packets.send(Bytes::from_static(b"first"))?;
        packets.send(Bytes::from_static(b"second"))?;
        send_stream(connected, writer_queue, pressure.clone());
        tokio::time::timeout(Duration::from_secs(5), async {
            while pressure.feedback().blocked_writes == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        assert_eq!(pressure.feedback().blocked_writes, 1);
        drop(packets);
        drop(accepting_connection);
        tokio::join!(guest.close(), host.close());
        Ok(())
    }
}
