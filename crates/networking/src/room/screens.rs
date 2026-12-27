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

struct OutgoingScreenPeer {
    connection: Connection,
    video: broadcast::Sender<Bytes>,
    watching: bool,
}

#[derive(Clone, Default)]
pub(super) struct ScreenEgress(Arc<Mutex<HashMap<String, OutgoingScreenPeer>>>);

impl ScreenEgress {
    pub(super) fn insert(
        &self,
        id: String,
        connection: Connection,
        video: broadcast::Sender<Bytes>,
        watching: bool,
    ) {
        self.0.lock().unwrap().insert(
            id,
            OutgoingScreenPeer {
                connection,
                video,
                watching,
            },
        );
    }

    pub(super) fn remove(&self, id: &str) {
        self.0.lock().unwrap().remove(id);
    }

    pub(super) fn set_watching(&self, id: &str, watching: bool) {
        if let Some(peer) = self.0.lock().unwrap().get_mut(id) {
            peer.watching = watching;
        }
    }

    pub(super) fn clear_viewers(&self) {
        for peer in self.0.lock().unwrap().values_mut() {
            peer.watching = false;
        }
    }

    pub(super) fn send_video(&self, frame: &Bytes) {
        for peer in self.0.lock().unwrap().values().filter(|peer| peer.watching) {
            let _ = peer.video.send(frame.clone());
        }
    }

    pub(super) fn send_audio(&self, packet: &Bytes, rejected: &AtomicU64) {
        for peer in self.0.lock().unwrap().values().filter(|peer| peer.watching) {
            if peer.connection.send_datagram(packet.clone()).is_err() {
                rejected.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

pub(super) async fn run_output(
    mut packets: mpsc::Receiver<Bytes>,
    mut shutdown: watch::Receiver<bool>,
    mut dispatch: impl FnMut(Bytes),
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
#[derive(Clone)]
pub struct ScreenDelivery {
    inputs: Arc<Mutex<HashMap<String, Weak<dyn VideoPacketSink>>>>,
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

    pub fn watch(&self, peer: &str, input: Weak<dyn VideoPacketSink>) {
        self.inputs.lock().unwrap().insert(peer.to_owned(), input);
    }

    pub fn unwatch(&self, peer: &str) {
        self.inputs.lock().unwrap().remove(peer);
        self.audio_inputs.lock().unwrap().remove(peer);
    }

    pub(super) fn is_watching(&self, peer: &str) -> bool {
        // Network-only fixtures consume video without opening a decoder.
        cfg!(feature = "test-support") || self.has_subscriber(peer)
    }

    pub(super) fn has_subscriber(&self, peer: &str) -> bool {
        self.inputs
            .lock()
            .unwrap()
            .get(peer)
            .is_some_and(|input| input.strong_count() > 0)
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
            .and_then(Weak::upgrade);
        if let Some(input) = input {
            input.submit(packet)
        } else {
            #[cfg(feature = "test-support")]
            let _ = self.unclaimed.try_send((peer.to_owned(), packet));
            false
        }
    }
}
