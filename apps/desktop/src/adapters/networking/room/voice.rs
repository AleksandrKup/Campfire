use crate::{media::voice_codec::VoiceHeader, voice_channels::VoiceChannel};
use bytes::Bytes;
use iroh::{PublicKey, endpoint::Connection};
#[cfg(test)]
use std::time::{Duration, Instant};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc as standard_channel},
};
use tokio::sync::{mpsc, watch};

const MAGIC: &[u8; 4] = b"CFVC";
const HEADER_BYTES: usize = 22;
#[cfg(test)]
const MAX_DISCARDED_PER_POLL: usize = 128;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct VoiceRoute {
    pub(super) channel: Option<VoiceChannel>,
    pub(super) epoch: u64,
}

impl VoiceRoute {
    fn joined(channel: VoiceChannel) -> Self {
        let epoch = loop {
            let candidate = rand::random();
            if candidate != 0 {
                break candidate;
            }
        };
        Self {
            channel: Some(channel),
            epoch,
        }
    }
}

#[derive(Clone)]
pub(super) struct LocalVoiceRoute(watch::Sender<VoiceRoute>);

impl LocalVoiceRoute {
    fn new() -> Self {
        Self(watch::channel(VoiceRoute::default()).0)
    }

    pub(super) fn current(&self) -> VoiceRoute {
        *self.0.borrow()
    }

    pub(super) fn subscribe(&self) -> watch::Receiver<VoiceRoute> {
        self.0.subscribe()
    }

    fn select(&self, channel: Option<VoiceChannel>) {
        if self.current().channel == channel {
            return;
        }
        let replacement = channel.map_or_else(VoiceRoute::default, VoiceRoute::joined);
        self.0.send_if_modified(|route| {
            if route.channel == channel {
                return false;
            }
            *route = replacement;
            true
        });
    }
}

pub(super) struct QueuedVoice {
    pub(super) route: VoiceRoute,
    pub(super) packet: Bytes,
}

#[derive(Clone)]
pub struct VoiceSender {
    queue: mpsc::Sender<QueuedVoice>,
    route: LocalVoiceRoute,
}

impl VoiceSender {
    pub(super) fn channel(capacity: usize) -> (Self, mpsc::Receiver<QueuedVoice>) {
        let (queue, receiver) = mpsc::channel(capacity);
        (
            Self {
                queue,
                route: LocalVoiceRoute::new(),
            },
            receiver,
        )
    }

    pub(super) fn local_route(&self) -> LocalVoiceRoute {
        self.route.clone()
    }

    pub(crate) fn select_channel(&self, channel: Option<VoiceChannel>) {
        self.route.select(channel);
    }

    pub(crate) fn capture_sender(&self) -> CaptureVoiceSender {
        CaptureVoiceSender {
            queue: self.queue.clone(),
            route: self.route.clone(),
            captured: self.route.current(),
        }
    }

    #[cfg(test)]
    pub(crate) fn apply_presence(&self, presence: &mut super::Presence) {
        presence.set_voice_route(self.route.current());
    }

    #[cfg(test)]
    pub fn blocking_send(&self, packet: Bytes) -> Result<(), mpsc::error::SendError<Bytes>> {
        let route = self.route.current();
        if route.channel.is_none() {
            return Err(mpsc::error::SendError(packet));
        }
        self.queue
            .blocking_send(QueuedVoice { route, packet })
            .map_err(|error| mpsc::error::SendError(error.0.packet))
    }
}

/// A microphone callback never inherits a later channel from a mutable sender.
#[derive(Clone)]
pub(crate) struct CaptureVoiceSender {
    queue: mpsc::Sender<QueuedVoice>,
    route: LocalVoiceRoute,
    captured: VoiceRoute,
}

impl CaptureVoiceSender {
    pub(crate) fn try_send_packet(&self, packet: Bytes) -> bool {
        #[cfg(test)]
        let header = VoiceHeader::parse(&packet);
        if self.captured.channel.is_none() || self.captured != self.route.current() {
            #[cfg(test)]
            if let Some(header) = header {
                crate::voice_timing_fixture::record(header, "route_rejected");
            }
            return false;
        }
        let result = self.queue.try_send(QueuedVoice {
            route: self.captured,
            packet,
        });
        #[cfg(test)]
        if let Some(header) = header {
            let stage = match &result {
                Ok(()) => "queued",
                Err(mpsc::error::TrySendError::Full(_)) => "queue_full",
                Err(mpsc::error::TrySendError::Closed(_)) => "queue_closed",
            };
            crate::voice_timing_fixture::record(header, stage);
        }
        result.is_ok()
    }
}

impl crate::media::audio::AudioPacketSender for CaptureVoiceSender {
    fn try_send_packet(&self, packet: Bytes) -> bool {
        CaptureVoiceSender::try_send_packet(self, packet)
    }
}

fn channel_tag(channel: VoiceChannel) -> u8 {
    match channel {
        VoiceChannel::General => 0,
        VoiceChannel::Games => 1,
        VoiceChannel::Chill => 2,
    }
}

fn channel_from_tag(tag: u8) -> Option<VoiceChannel> {
    match tag {
        0 => Some(VoiceChannel::General),
        1 => Some(VoiceChannel::Games),
        2 => Some(VoiceChannel::Chill),
        _ => None,
    }
}

pub(super) fn encode(packet: &QueuedVoice, destination: VoiceRoute) -> Option<Bytes> {
    let channel = packet.route.channel?;
    if destination.channel != Some(channel)
        || packet.route.epoch == 0
        || destination.epoch == 0
        || VoiceHeader::parse(&packet.packet).is_none()
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(HEADER_BYTES + packet.packet.len());
    bytes.extend_from_slice(MAGIC);
    bytes.push(1);
    bytes.push(channel_tag(channel));
    bytes.extend_from_slice(&packet.route.epoch.to_be_bytes());
    bytes.extend_from_slice(&destination.epoch.to_be_bytes());
    bytes.extend_from_slice(&packet.packet);
    Some(bytes.into())
}

#[derive(Clone, Copy)]
struct PeerVoiceState {
    route: VoiceRoute,
    active: bool,
}

/// Each connection owns a distinct gate. A replaced connection cannot revive it.
#[derive(Clone)]
pub(super) struct PeerVoiceGate(Arc<Mutex<PeerVoiceState>>);

impl PeerVoiceGate {
    pub(super) fn new(route: VoiceRoute) -> Self {
        Self(Arc::new(Mutex::new(PeerVoiceState {
            route,
            active: true,
        })))
    }

    pub(super) fn update(&self, route: VoiceRoute) {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.active {
            state.route = route;
        }
    }

    pub(super) fn close(&self) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .active = false;
    }
}

pub(super) struct OutgoingVoicePeer {
    pub(super) connection: Connection,
    pub(super) gate: PeerVoiceGate,
    #[cfg(test)]
    pub(super) trace: Option<crate::voice_timing_fixture::TraceRoute>,
}

#[derive(Clone, Default)]
pub(super) struct VoiceEgress(Arc<Mutex<HashMap<String, OutgoingVoicePeer>>>);

impl VoiceEgress {
    pub(super) fn insert(&self, id: String, peer: OutgoingVoicePeer) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(id, peer);
    }

    pub(super) fn remove(&self, id: &str) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(id);
    }

    pub(super) async fn run(
        self,
        mut audio: mpsc::Receiver<QueuedVoice>,
        voice_route: LocalVoiceRoute,
        mut shutdown: watch::Receiver<bool>,
        admission: Arc<super::admission::Admission>,
        own_id: PublicKey,
    ) {
        loop {
            tokio::select! {
                biased;
                _ = shutdown.wait_for(|stopped| *stopped) => return,
                packet = audio.recv() => {
                    let Some(packet) = packet else { return; };
                    self.send(&packet, &voice_route, &admission, own_id);
                }
            }
        }
    }

    fn send(
        &self,
        packet: &QueuedVoice,
        voice_route: &LocalVoiceRoute,
        admission: &super::admission::Admission,
        own_id: PublicKey,
    ) {
        #[cfg(test)]
        let header = VoiceHeader::parse(&packet.packet);
        #[cfg(test)]
        if let Some(header) = header {
            crate::voice_timing_fixture::record(header, "dequeued");
        }
        if packet.route != voice_route.current()
            || packet.route.channel.is_none()
            || admission.access.is_revoked(own_id)
        {
            return;
        }
        let peers = self.0.lock().unwrap_or_else(|error| error.into_inner());
        for peer in peers.values() {
            if packet.route != voice_route.current() {
                break;
            }
            let state = peer
                .gate
                .0
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if state.active
                && let Some(encoded) = encode(packet, state.route)
            {
                let _result = peer.connection.send_datagram(encoded);
                #[cfg(test)]
                if let (Some(header), Some(trace)) = (header, peer.trace) {
                    let stage = if _result.is_ok() {
                        "send_ok"
                    } else {
                        "send_error"
                    };
                    crate::voice_timing_fixture::record_route(header, stage, trace);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct PeerVoiceGates(HashMap<String, PeerVoiceGate>);

impl PeerVoiceGates {
    pub(super) fn insert(&mut self, peer: String, route: VoiceRoute) -> PeerVoiceGate {
        let gate = PeerVoiceGate::new(route);
        if let Some(previous) = self.0.insert(peer, gate.clone()) {
            previous.close();
        }
        gate
    }

    pub(super) fn update(&self, peer: &str, route: VoiceRoute) {
        if let Some(gate) = self.0.get(peer) {
            gate.update(route);
        }
    }

    pub(super) fn remove(&mut self, peer: &str) {
        if let Some(gate) = self.0.remove(peer) {
            gate.close();
        }
    }
}

impl Drop for PeerVoiceGates {
    fn drop(&mut self) {
        for gate in self.0.values() {
            gate.close();
        }
    }
}

pub(super) struct ReceivedVoice {
    peer: String,
    channel: VoiceChannel,
    source_epoch: u64,
    destination_epoch: u64,
    packet: Bytes,
    gate: PeerVoiceGate,
}

impl ReceivedVoice {
    pub(super) fn parse(
        peer: &str,
        bytes: Bytes,
        gate: &PeerVoiceGate,
        local: VoiceRoute,
    ) -> Option<Self> {
        if bytes.len() <= HEADER_BYTES || !bytes.starts_with(MAGIC) || bytes[4] != 1 {
            return None;
        }
        let received = Self {
            peer: peer.into(),
            channel: channel_from_tag(bytes[5])?,
            source_epoch: u64::from_be_bytes(bytes[6..14].try_into().ok()?),
            destination_epoch: u64::from_be_bytes(bytes[14..22].try_into().ok()?),
            packet: bytes.slice(HEADER_BYTES..),
            gate: gate.clone(),
        };
        let accepted =
            received.accepted_by(local) && VoiceHeader::parse(&received.packet).is_some();
        #[cfg(test)]
        if accepted && let Some(header) = VoiceHeader::parse(&received.packet) {
            crate::voice_timing_fixture::record(header, "network");
        }
        accepted.then_some(received)
    }

    fn accepted_by(&self, local: VoiceRoute) -> bool {
        let peer = self
            .gate
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.matches_routes(local, &peer)
    }

    fn matches_routes(&self, local: VoiceRoute, peer: &PeerVoiceState) -> bool {
        peer.active
            && local.channel == Some(self.channel)
            && peer.route.channel == Some(self.channel)
            && self.source_epoch != 0
            && self.source_epoch == peer.route.epoch
            && self.destination_epoch != 0
            && self.destination_epoch == local.epoch
    }
}

type VoiceCallback = Arc<dyn Fn(String, Bytes) + Send + Sync>;
type PlaybackDestination = Arc<Mutex<Option<VoiceCallback>>>;

/// The callback only queues encoded audio; it must not mutate room routes.
/// Holding this lease keeps playback attached to the current audio output.
pub(crate) struct VoiceSubscription {
    destination: PlaybackDestination,
    callback: VoiceCallback,
}

impl Drop for VoiceSubscription {
    fn drop(&mut self) {
        let mut destination = self
            .destination
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if destination
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &self.callback))
        {
            destination.take();
        }
    }
}

#[derive(Clone)]
pub(super) struct VoiceDelivery {
    queue: standard_channel::SyncSender<ReceivedVoice>,
    route: LocalVoiceRoute,
    destination: PlaybackDestination,
}

impl VoiceDelivery {
    pub(super) fn send(&self, received: ReceivedVoice) {
        let destination = self
            .destination
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(callback) = destination.as_ref() {
            // Route changes and peer invalidation must finish before the UI
            // clears playback. Keep both guards until the short inbox enqueue
            // completes, so an old route cannot refill a cleared output.
            let local = self.route.0.borrow();
            let peer = received
                .gate
                .0
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if received.matches_routes(*local, &peer) {
                callback(received.peer.clone(), received.packet.clone());
            }
        } else {
            let _ = self.queue.try_send(received);
        }
    }
}

pub struct VoiceEvents {
    queue: standard_channel::Receiver<ReceivedVoice>,
    #[cfg(test)]
    route: LocalVoiceRoute,
    destination: PlaybackDestination,
}

impl VoiceEvents {
    pub(super) fn channel(route: LocalVoiceRoute) -> (VoiceDelivery, Self) {
        Self::channel_with_capacity(route, 128)
    }

    fn channel_with_capacity(route: LocalVoiceRoute, capacity: usize) -> (VoiceDelivery, Self) {
        let (sender, queue) = standard_channel::sync_channel(capacity);
        let destination = PlaybackDestination::default();
        (
            VoiceDelivery {
                queue: sender,
                route: route.clone(),
                destination: destination.clone(),
            },
            Self {
                queue,
                #[cfg(test)]
                route,
                destination,
            },
        )
    }

    pub(crate) fn subscribe(
        &self,
        callback: impl Fn(String, Bytes) + Send + Sync + 'static,
    ) -> VoiceSubscription {
        let callback: VoiceCallback = Arc::new(callback);
        let mut destination = self
            .destination
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        // Producers hold the same lock, so this drain is bounded and cannot be
        // refilled until the new destination is installed.
        while self.queue.try_recv().is_ok() {}
        *destination = Some(callback.clone());
        VoiceSubscription {
            destination: self.destination.clone(),
            callback,
        }
    }

    #[cfg(test)]
    pub fn try_recv(&self) -> Result<(String, Bytes), standard_channel::TryRecvError> {
        // A producer can refill a bounded queue while we drain it. Keep a bad or
        // obsolete producer from monopolizing the GUI's polling thread.
        for _ in 0..MAX_DISCARDED_PER_POLL {
            let received = self.queue.try_recv()?;
            if received.accepted_by(self.route.current()) {
                return Ok((received.peer, received.packet));
            }
        }
        Err(standard_channel::TryRecvError::Empty)
    }

    #[cfg(test)]
    pub fn recv_timeout(
        &self,
        timeout: Duration,
    ) -> Result<(String, Bytes), standard_channel::RecvTimeoutError> {
        let started = Instant::now();
        let mut first = true;
        loop {
            if !first && started.elapsed() >= timeout {
                return Err(standard_channel::RecvTimeoutError::Timeout);
            }
            first = false;
            let received = self
                .queue
                .recv_timeout(timeout.saturating_sub(started.elapsed()))?;
            if received.accepted_by(self.route.current()) {
                return Ok((received.peer, received.packet));
            }
        }
    }
}

#[cfg(test)]
mod tests;
