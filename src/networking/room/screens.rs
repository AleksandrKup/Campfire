use crate::media::{audio::ScreenAudioInput, video::PlayerInput};
use bytes::Bytes;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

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

    pub(crate) fn watch(&self, peer: &str, input: Weak<PlayerInput>) {
        self.inputs.lock().unwrap().insert(peer.to_owned(), input);
    }

    pub(crate) fn unwatch(&self, peer: &str) {
        self.inputs.lock().unwrap().remove(peer);
        self.audio_inputs.lock().unwrap().remove(peer);
    }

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
