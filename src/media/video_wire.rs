use bytes::Bytes;
use iroh::endpoint::{Connection, PathId, PathStats, RecvStream, SendStream};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::broadcast,
};

mod egress;

pub(crate) use egress::{VideoEgressFeedback, VideoSendPressure};
use egress::{VideoPathDelay, VideoPathLoss};

const VIDEO_SEND_TIMEOUT: Duration = Duration::from_millis(250);

fn selected_path_stats(connection: &Connection) -> Option<(PathId, PathStats)> {
    let paths = connection.paths();
    let path = paths.iter().find(|path| path.is_selected())?;
    Some((path.id(), path.stats()))
}

// Each GOP is an ordered QUIC stream. No per-frame stream handshake or ACK wait.
// Falling behind discards the whole damaged GOP and resumes at an IDR.
pub(crate) fn send_stream(
    connection: Connection,
    mut packets: broadcast::Receiver<Bytes>,
    pressure: Arc<VideoSendPressure>,
) {
    tokio::spawn(async move {
        let mut stream: Option<SendStream> = None;
        let mut delay = VideoPathDelay::default();
        let mut loss = VideoPathLoss::default();
        let mut selected_path = None;
        loop {
            let bytes = tokio::select! {
                _ = connection.closed() => break,
                packet = packets.recv() => match packet {
                    Ok(bytes) => bytes,
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        pressure.record();
                        reset_video_stream(&mut stream);
                        continue;
                    }
                    Err(_) => break,
                },
            };
            let Ok(packet) = crate::media::video::EncodedVideoPacket::parse(bytes.clone()) else {
                reset_video_stream(&mut stream);
                continue;
            };
            if packet.keyframe {
                if let Some(mut old) = stream.take() {
                    let _ = old.finish();
                }
                stream = match tokio::time::timeout(VIDEO_SEND_TIMEOUT, connection.open_uni()).await
                {
                    Ok(Ok(stream)) => Some(stream),
                    Ok(Err(_)) => break,
                    Err(_) => {
                        pressure.record();
                        continue;
                    }
                };
                if let Some(send_stream) = &stream {
                    let _ = send_stream.set_priority(5);
                }
            }
            let Some(send_stream) = &mut stream else {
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
                }
                pressure.observe_path_rtt(now, statistics.rtt);
                pressure.observe_bandwidth(now, statistics.bandwidth_estimate);
                if loss.observe(now, statistics.sent_bytes, statistics.lost_bytes) {
                    pressure.record_loss();
                }
            }
            let result = tokio::time::timeout(VIDEO_SEND_TIMEOUT, async {
                send_stream.write_u32(bytes.len() as u32).await?;
                send_stream.write_all(&bytes).await?;
                Ok::<(), anyhow::Error>(())
            })
            .await;
            if result.is_err() {
                pressure.record();
            }
            if !matches!(result, Ok(Ok(()))) {
                reset_video_stream(&mut stream);
            }
        }
        reset_video_stream(&mut stream);
    });
}

fn reset_video_stream(stream: &mut Option<SendStream>) {
    if let Some(mut send_stream) = stream.take() {
        let _ = send_stream.reset(2u32.into());
    }
}

pub fn receive(connection: Connection, peer: String, output: mpsc::SyncSender<(String, Bytes)>) {
    tokio::spawn(async move {
        while let Ok(mut stream) = connection.accept_uni().await {
            let mut first = true;
            loop {
                let result = tokio::time::timeout(
                    Duration::from_millis(750),
                    read_video_packet(&mut stream),
                )
                .await;
                let Ok(Ok(bytes)) = result else {
                    let _ = stream.stop(2u32.into());
                    break;
                };
                let Ok(packet) = crate::media::video::EncodedVideoPacket::parse(bytes.clone())
                else {
                    let _ = stream.stop(2u32.into());
                    break;
                };
                if first && !packet.keyframe {
                    let _ = stream.stop(2u32.into());
                    break;
                }
                first = false;
                // A full queue drops a packet; decoder sequence checks then wait for an IDR.
                let _ = output.try_send((peer.clone(), bytes));
            }
        }
    });
}

async fn read_video_packet(stream: &mut RecvStream) -> anyhow::Result<Bytes> {
    let length = stream.read_u32().await? as usize;
    anyhow::ensure!(
        length <= crate::media::video::MAX_VIDEO_PACKET_BYTES,
        "Видеопакет слишком большой"
    );
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(Bytes::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::networking::room::loopback_endpoint_builder;
    use anyhow::Context;

    #[tokio::test]
    async fn video_writer_reports_pressure_when_its_queue_has_lagged() -> anyhow::Result<()> {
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
        let accepting_connection = accepted?;
        let pressure = Arc::new(VideoSendPressure::default());
        let (packets, writer_queue) = broadcast::channel(1);
        packets.send(Bytes::from_static(b"first"))?;
        packets.send(Bytes::from_static(b"second"))?;
        send_stream(connected?, writer_queue, pressure.clone());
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
