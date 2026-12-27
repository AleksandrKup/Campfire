use super::{Presence, protocol::RoomMessage};
use crate::video_wire::{CapturedVideo, VideoSendPressure};
use bytes::Bytes;
use campfire_application::screen_share::VideoPacketSink;
use campfire_audio::ScreenAudioInput;
use iroh::endpoint::Connection;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::{broadcast, mpsc, watch};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WatchTarget {
    Stop,
    Legacy,
    Broadcast(u64),
}

impl WatchTarget {
    pub(super) fn select(broadcast_id: Option<u64>) -> Self {
        broadcast_id.map_or(Self::Legacy, Self::Broadcast)
    }

    pub(super) fn send(self, sender: &mpsc::Sender<RoomMessage>) -> bool {
        let request = match self {
            Self::Broadcast(id) => RoomMessage::WatchBroadcast(id),
            Self::Legacy => RoomMessage::Watch(true),
            Self::Stop => RoomMessage::Watch(false),
        };
        matches!(
            sender.try_send(request),
            Err(mpsc::error::TrySendError::Full(_))
        )
    }

    pub(super) fn matches_publisher(self, publisher: &Presence) -> bool {
        match self {
            Self::Broadcast(id) => publisher.sharing && publisher.broadcast_id == Some(id),
            Self::Legacy => publisher.broadcast_id.is_none(),
            Self::Stop => true,
        }
    }
}

struct VideoSubscription {
    frames: broadcast::Sender<CapturedVideo>,
    writer: tokio::task::AbortHandle,
}

impl VideoSubscription {
    fn start(connection: &Connection, pressure: &Arc<VideoSendPressure>) -> Self {
        let (frames, receiver) = broadcast::channel(16);
        let writer = crate::video_wire::send_stream(connection.clone(), receiver, pressure.clone());
        Self { frames, writer }
    }
}

impl Drop for VideoSubscription {
    fn drop(&mut self) {
        // Closing a broadcast sender alone lets its receiver drain old frames.
        self.writer.abort();
    }
}

struct OutgoingScreenPeer {
    connection: Connection,
    subscription: Option<VideoSubscription>,
}

#[derive(Clone)]
pub(super) struct ScreenEgress {
    peers: Arc<Mutex<HashMap<String, OutgoingScreenPeer>>>,
    pressure: Arc<VideoSendPressure>,
}

impl ScreenEgress {
    pub(super) fn new(pressure: Arc<VideoSendPressure>) -> Self {
        Self {
            peers: Arc::default(),
            pressure,
        }
    }

    pub(super) fn insert(&self, id: String, connection: Connection, watching: bool) {
        let subscription = watching.then(|| VideoSubscription::start(&connection, &self.pressure));
        self.peers.lock().unwrap().insert(
            id,
            OutgoingScreenPeer {
                connection,
                subscription,
            },
        );
    }

    pub(super) fn remove(&self, id: &str) {
        self.peers.lock().unwrap().remove(id);
    }

    pub(super) fn set_watching(&self, id: &str, watching: bool) {
        if let Some(peer) = self.peers.lock().unwrap().get_mut(id)
            && watching != peer.subscription.is_some()
        {
            peer.subscription =
                watching.then(|| VideoSubscription::start(&peer.connection, &self.pressure));
        }
    }

    pub(super) fn clear_viewers(&self) {
        for peer in self.peers.lock().unwrap().values_mut() {
            peer.subscription = None;
        }
    }

    pub(super) fn send_video(&self, frame: &CapturedVideo) {
        for subscription in self
            .peers
            .lock()
            .unwrap()
            .values()
            .filter_map(|peer| peer.subscription.as_ref())
        {
            let _ = subscription.frames.send(frame.clone());
        }
    }

    pub(super) fn send_audio(
        &self,
        packet: campfire_audio::desktop_capture::CapturedAudio,
        rejected: &AtomicU64,
    ) {
        // Check the generation under the peer lock so a last-leave/first-join
        // cannot swap the destinations between validation and dispatch.
        let peers = self.peers.lock().unwrap();
        let Some(bytes) = packet.into_current(self.pressure.audio_audience()) else {
            return;
        };
        for peer in peers.values().filter(|peer| peer.subscription.is_some()) {
            if peer.connection.send_datagram(bytes.clone()).is_err() {
                rejected.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

pub(super) async fn run_output<Packet>(
    mut packets: mpsc::Receiver<Packet>,
    mut shutdown: watch::Receiver<bool>,
    mut dispatch: impl FnMut(Packet),
) {
    loop {
        tokio::select! {
            biased;
            _ = shutdown.wait_for(|stopped| *stopped) => return,
            packet = packets.recv() => {
                let Some(packet) = packet else { return; };
                dispatch(packet);
            }
        }
    }
}

/// Each room feeds watched streams directly into their bounded decoder queues.
struct VideoInput {
    sink: Weak<dyn VideoPacketSink>,
    target: WatchTarget,
}

#[derive(Clone)]
pub struct ScreenDelivery {
    inputs: Arc<Mutex<HashMap<String, VideoInput>>>,
    audio_inputs: Arc<Mutex<HashMap<String, Weak<ScreenAudioInput>>>>,
    #[cfg(feature = "test-support")]
    unclaimed: std::sync::mpsc::SyncSender<(String, Bytes)>,
    #[cfg(feature = "test-support")]
    unclaimed_audio: std::sync::mpsc::SyncSender<(String, Bytes)>,
}

impl ScreenDelivery {
    pub(super) fn new(
        #[cfg(feature = "test-support")] unclaimed: std::sync::mpsc::SyncSender<(String, Bytes)>,
        #[cfg(feature = "test-support")] unclaimed_audio: std::sync::mpsc::SyncSender<(
            String,
            Bytes,
        )>,
    ) -> Self {
        Self {
            inputs: Default::default(),
            audio_inputs: Default::default(),
            #[cfg(feature = "test-support")]
            unclaimed,
            #[cfg(feature = "test-support")]
            unclaimed_audio,
        }
    }

    pub fn watch(&self, peer: &str, input: Weak<dyn VideoPacketSink>, broadcast_id: Option<u64>) {
        self.inputs.lock().unwrap().insert(
            peer.to_owned(),
            VideoInput {
                sink: input,
                target: WatchTarget::select(broadcast_id),
            },
        );
    }

    pub fn unwatch(&self, peer: &str) {
        self.inputs.lock().unwrap().remove(peer);
        self.audio_inputs.lock().unwrap().remove(peer);
    }

    pub(super) fn is_watching(&self, peer: &str) -> bool {
        // Network-only fixtures consume video without opening a decoder.
        cfg!(feature = "test-support") || self.subscription(peer).is_some()
    }

    pub(super) fn subscription(&self, peer: &str) -> Option<WatchTarget> {
        self.inputs
            .lock()
            .unwrap()
            .get(peer)
            .filter(|input| input.sink.strong_count() > 0)
            .map(|input| input.target)
    }

    pub fn watch_audio(&self, peer: &str, input: Weak<ScreenAudioInput>) {
        self.audio_inputs
            .lock()
            .unwrap()
            .insert(peer.to_owned(), input);
    }

    pub(super) fn deliver_audio(&self, peer: &str, packet: Bytes) {
        let input = self
            .audio_inputs
            .lock()
            .unwrap()
            .get(peer)
            .and_then(Weak::upgrade);
        if let Some(input) = input {
            input.submit(packet);
        } else {
            #[cfg(feature = "test-support")]
            let _ = self.unclaimed_audio.try_send((peer.to_owned(), packet));
        }
    }

    pub(super) fn deliver(&self, peer: &str, packet: Bytes) -> bool {
        let input = self
            .inputs
            .lock()
            .unwrap()
            .get(peer)
            .and_then(|input| input.sink.upgrade());
        if let Some(input) = input {
            input.submit(packet)
        } else {
            #[cfg(feature = "test-support")]
            let _ = self.unclaimed.try_send((peer.to_owned(), packet));
            false
        }
    }
}
