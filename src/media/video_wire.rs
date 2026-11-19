use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream, SendStream};
use std::{sync::mpsc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::broadcast,
};

// Each GOP is an ordered QUIC stream. No per-frame stream handshake or ACK wait.
// Falling behind discards the whole damaged GOP and resumes at an IDR.
pub fn send_stream(connection: Connection, mut packets: broadcast::Receiver<Bytes>) {
    tokio::spawn(async move {
        let mut stream: Option<SendStream> = None;
        loop {
            let bytes = tokio::select! {
                _ = connection.closed() => break,
                packet = packets.recv() => match packet {
                    Ok(bytes) => bytes,
                    Err(broadcast::error::RecvError::Lagged(_)) => {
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
                stream = match connection.open_uni().await {
                    Ok(stream) => Some(stream),
                    Err(_) => break,
                };
                if let Some(send_stream) = &stream {
                    let _ = send_stream.set_priority(5);
                }
            }
            let Some(send_stream) = &mut stream else {
                continue;
            };
            let result = tokio::time::timeout(Duration::from_millis(250), async {
                send_stream.write_u32(bytes.len() as u32).await?;
                send_stream.write_all(&bytes).await?;
                Ok::<(), anyhow::Error>(())
            })
            .await;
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
