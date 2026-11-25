use crate::media::{audio::ScreenAudioInput, video::PlayerInput};
use bytes::Bytes;
use iroh::endpoint::Connection;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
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

    pub(super) fn send_audio(&self, packet: &Bytes) {
        for peer in self.0.lock().unwrap().values().filter(|peer| peer.watching) {
            let _ = peer.connection.send_datagram(packet.clone());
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
pub(crate) struct ScreenDelivery {
    inputs: Arc<Mutex<HashMap<String, Weak<PlayerInput>>>>,
    audio_inputs: Arc<Mutex<HashMap<String, Weak<ScreenAudioInput>>>>,
    #[cfg(test)]
    unclaimed: std::sync::mpsc::SyncSender<(String, Bytes)>,
    #[cfg(test)]
    unclaimed_audio: std::sync::mpsc::SyncSender<(String, Bytes)>,
}

impl ScreenDelivery {
    pub(super) fn new(
        #[cfg(test)] unclaimed: std::sync::mpsc::SyncSender<(String, Bytes)>,
        #[cfg(test)] unclaimed_audio: std::sync::mpsc::SyncSender<(String, Bytes)>,
    ) -> Self {
        Self {
            inputs: Default::default(),
            audio_inputs: Default::default(),
            #[cfg(test)]
            unclaimed,
            #[cfg(test)]
            unclaimed_audio,
        }
    }

    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the Iced stream viewer is pending")
    )]
    pub(crate) fn watch(&self, peer: &str, input: Weak<PlayerInput>) {
        self.inputs.lock().unwrap().insert(peer.to_owned(), input);
    }

    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the Iced stream viewer is pending")
    )]
    pub(crate) fn unwatch(&self, peer: &str) {
        self.inputs.lock().unwrap().remove(peer);
        self.audio_inputs.lock().unwrap().remove(peer);
    }

    pub(super) fn is_watching(&self, peer: &str) -> bool {
        // Network-only fixtures consume video without opening a decoder.
        cfg!(test)
            || self
                .inputs
                .lock()
                .unwrap()
                .get(peer)
                .is_some_and(|input| input.strong_count() > 0)
    }

    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the Iced stream viewer is pending")
    )]
    pub(crate) fn watch_audio(&self, peer: &str, input: Weak<ScreenAudioInput>) {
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
            #[cfg(test)]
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
            #[cfg(test)]
            let _ = self.unclaimed.try_send((peer.to_owned(), packet));
            false
        }
    }
}
