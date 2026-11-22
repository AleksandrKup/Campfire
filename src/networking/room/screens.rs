use crate::media::video::PlayerInput;
use bytes::Bytes;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};

/// Each room feeds watched streams directly into their bounded decoder queues.
#[derive(Clone)]
pub(crate) struct ScreenDelivery {
    inputs: Arc<Mutex<HashMap<String, Weak<PlayerInput>>>>,
    #[cfg(test)]
    unclaimed: std::sync::mpsc::SyncSender<(String, Bytes)>,
}

impl ScreenDelivery {
    pub(super) fn new(
        #[cfg(test)] unclaimed: std::sync::mpsc::SyncSender<(String, Bytes)>,
    ) -> Self {
        Self {
            inputs: Default::default(),
            #[cfg(test)]
            unclaimed,
        }
    }

    pub(crate) fn watch(&self, peer: &str, input: Weak<PlayerInput>) {
        self.inputs.lock().unwrap().insert(peer.to_owned(), input);
    }

    pub(crate) fn unwatch(&self, peer: &str) {
        self.inputs.lock().unwrap().remove(peer);
    }

    pub(super) fn deliver(&self, peer: &str, packet: Bytes) {
        let input = self
            .inputs
            .lock()
            .unwrap()
            .get(peer)
            .and_then(Weak::upgrade);
        if let Some(input) = input {
            input.submit(packet);
        } else {
            #[cfg(test)]
            let _ = self.unclaimed.try_send((peer.to_owned(), packet));
        }
    }
}
